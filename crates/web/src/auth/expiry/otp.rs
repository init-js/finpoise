//! Single-use registration codes. The request ID is public, the code is delivered separately.
use super::{signing::monthly_key, ExpiryStore};
use axum::http::StatusCode;
use openssl::{bn::BigNum, hash::MessageDigest, pkey::PKey, sign::Signer};
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use std::time::Duration;
use uuid::Uuid;

pub(crate) const ATTEMPTS: u8 = 5;

pub(crate) const COOLDOWN: u64 = 30;

fn random_code() -> Result<String, openssl::error::ErrorStack> {
    let mut n = BigNum::new()?;
    BigNum::from_u32(1_000_000)?.rand_range(&mut n)?;
    Ok(format!("{:0>6}", n.to_dec_str()?.to_string()))
}

fn verifier(key: &[u8; 32], request: Uuid, address: &str, code: &str) -> rusqlite::Result<Vec<u8>> {
    let mac = || -> Result<_, openssl::error::ErrorStack> {
        let key = PKey::hmac(key)?;
        let mut signer = Signer::new(MessageDigest::sha256(), &key)?;
        signer.update(b"finpoise-registration-v1")?;
        signer.update(request.as_bytes())?;
        signer.update(address.as_bytes())?;
        signer.update(code.as_bytes())?;
        signer.sign_to_vec()
    };
    mac().map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
}

impl ExpiryStore {
    pub(crate) async fn issue_otp(
        &self,
        request: Uuid,
        address: String,
        ttl: Duration,
    ) -> Result<String, StatusCode> {
        self.run(move|db|{
            let tx=db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let now:i64=tx.query_row("SELECT unixepoch()",[],|row|row.get(0))?;
            let limited:bool=tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM registration_otp WHERE address=?1 AND resend_at>?2)
                 OR (SELECT count(*) FROM registration_otp WHERE address<>?1 AND remaining>0 AND expires>?2)>=64",
                 params![address,now],|row|row.get(0))?;
            if limited{return Ok(None)}
            let expires=now+ttl.as_secs() as i64;
            let (kid,key)=monthly_key(&tx,'o',now,expires)?;
            let code=random_code().map_err(|e|rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
            let digest=verifier(&key,request,&address,&code)?;
            // One row per normalized address. Resending invalidates the previous request.
            tx.execute("INSERT OR REPLACE INTO registration_otp
                (address,request,kid,verifier,remaining,expires,resend_at)
                VALUES (?1,?2,?3,?4,?5,?6,?7)",
                params![address,request.as_bytes(),kid,digest,ATTEMPTS,expires,now+COOLDOWN as i64])?;
            tx.commit()?;
            Ok(Some(code))
        }).await?.ok_or(StatusCode::TOO_MANY_REQUESTS)
    }

    pub(crate) async fn discard_otp(&self, request: Uuid) -> Result<(), StatusCode> {
        self.run(move |db| {
            db.execute(
                "DELETE FROM registration_otp WHERE request=?1",
                [request.as_bytes()],
            )
        })
        .await?;
        Ok(())
    }

    pub(crate) async fn redeem_otp(
        &self,
        request: Uuid,
        code: &str,
    ) -> Result<Option<String>, StatusCode> {
        let code = if code.len() == 6 && code.bytes().all(|c| c.is_ascii_digit()) {
            code.to_owned()
        } else {
            String::new()
        };
        self.run(move|db|{
            let tx=db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let row=tx.query_row("SELECT address,secret,verifier,remaining FROM registration_otp
                JOIN session_keys USING(kid) WHERE request=?1 AND remaining>0 AND expires>unixepoch()",
                [request.as_bytes()],|r|Ok((r.get::<_,String>(0)?,r.get::<_,[u8;32]>(1)?,r.get::<_,[u8;32]>(2)?,r.get::<_,u8>(3)?))).optional()?;
            let Some((address,key,expected,remaining))=row else{return Ok(None)};
            let valid=openssl::memcmp::eq(&expected,&verifier(&key,request,&address,&code)?);
            // Retain the cooldown even after success or exhaustion.
            let left=if valid {0}else{remaining-1};
            tx.execute("UPDATE registration_otp SET remaining=?1,verifier=CASE WHEN ?1=0 THEN NULL ELSE verifier END WHERE request=?2",params![left,request.as_bytes()])?;
            tx.commit()?;
            Ok(valid.then_some(address))
        }).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn resend_replaces_the_old_code_and_five_failures_lock_the_new_one() {
        let db = ExpiryStore::memory();
        let address = "signup@example.test".to_string();
        let first = Uuid::new_v4();
        let next = Uuid::new_v4();
        let ttl = Duration::from_secs(600);
        let old = db.issue_otp(first, address.clone(), ttl).await.unwrap();
        assert_eq!(old.len(), 6);
        assert!(old.bytes().all(|b| b.is_ascii_digit()));
        assert_eq!(
            db.issue_otp(next, address.clone(), ttl).await,
            Err(StatusCode::TOO_MANY_REQUESTS)
        );
        db.run(|db| db.execute("UPDATE registration_otp SET resend_at=0", []))
            .await
            .unwrap();
        let code = db.issue_otp(next, address.clone(), ttl).await.unwrap();
        assert_eq!(db.redeem_otp(first, &old).await.unwrap(), None);
        let wrong = if code == "000000" { "000001" } else { "000000" };
        for _ in 0..ATTEMPTS {
            assert_eq!(db.redeem_otp(next, wrong).await.unwrap(), None);
        }
        assert_eq!(db.redeem_otp(next, &code).await.unwrap(), None);
        assert_eq!(
            db.issue_otp(first, address, ttl).await,
            Err(StatusCode::TOO_MANY_REQUESTS)
        );
    }

    #[tokio::test]
    async fn only_one_worker_can_redeem_and_expired_codes_are_rejected() {
        let path = std::env::temp_dir().join(format!("{}.sqlite3", Uuid::new_v4()));
        let a = ExpiryStore::open(path.clone()).await.unwrap();
        let b = ExpiryStore::open(path.clone()).await.unwrap();
        let id = Uuid::new_v4();
        let ttl = Duration::from_secs(600);
        let code = a.issue_otp(id, "a@example.test".into(), ttl).await.unwrap();
        let (x, y) = tokio::join!(a.redeem_otp(id, &code), b.redeem_otp(id, &code));
        assert_eq!(
            x.unwrap().into_iter().chain(y.unwrap()).collect::<Vec<_>>(),
            vec!["a@example.test"]
        );
        let id = Uuid::new_v4();
        let code = a.issue_otp(id, "b@example.test".into(), ttl).await.unwrap();
        a.run(|db| db.execute("UPDATE registration_otp SET expires=0,resend_at=0", []))
            .await
            .unwrap();
        assert_eq!(b.redeem_otp(id, &code).await.unwrap(), None);
        a.purge_expired().await.unwrap();
        assert_eq!(
            b.run(
                |db| db.query_row("SELECT count(*) FROM registration_otp", [], |r| r
                    .get::<_, i64>(0))
            )
            .await
            .unwrap(),
            0
        );
        drop((a, b));
        std::fs::remove_file(path).unwrap();
    }
}
