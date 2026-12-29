//! Separate monthly HMAC keys for sessions and email confirmations. The session row remains authoritative
//! for revocation. The signed payload contains no user or portfolio information.
use super::ExpiryStore;
use crate::auth::{Confirmation, INTERNAL};
use axum::http::{HeaderMap, StatusCode};
use jsonwebtoken::{
    decode, decode_header, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation,
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use uuid::Uuid;

#[derive(Clone, Serialize, Deserialize)]
struct Claims {
    jti: Uuid,
    exp: i64,
}

fn fingerprint(bytes: &[u8]) -> Uuid {
    let digest = openssl::sha::sha256(bytes);
    Uuid::from_bytes(digest[..16].try_into().unwrap())
}

#[derive(Clone, Copy)]
enum Purpose {
    Session,
    Confirmation,
}

impl Purpose {
    fn prefix(self) -> char {
        match self {
            Self::Session => 'k',
            Self::Confirmation => 'c',
        }
    }

    fn typ(self) -> &'static str {
        match self {
            Self::Session => "JWT",
            Self::Confirmation => "finpoise-confirmation+jwt",
        }
    }
}

pub(super) fn monthly_key(
    tx: &rusqlite::Transaction<'_>,
    prefix: char,
    now: i64,
    expires: i64,
) -> rusqlite::Result<(String, [u8; 32])> {
    let kid: String = tx.query_row(
        "SELECT ?2 || strftime('%Y%m',?1,'unixepoch')",
        params![now, prefix.to_string()],
        |row| row.get(0),
    )?;
    let mut candidate = [0u8; 32];
    openssl::rand::rand_bytes(&mut candidate)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    let secret: [u8; 32] = tx.query_row(
        "INSERT INTO session_keys(kid,secret,retain_until) VALUES (?1,?2,?3)
         ON CONFLICT(kid) DO UPDATE SET retain_until=max(retain_until,excluded.retain_until)
         RETURNING secret",
        params![kid, candidate, expires],
        |row| row.get(0),
    )?;
    Ok((kid, secret))
}

fn sign_token(
    tx: &rusqlite::Transaction<'_>,
    purpose: Purpose,
    jti: Uuid,
    now: i64,
    expires: i64,
) -> rusqlite::Result<String> {
    let (kid, secret) = monthly_key(tx, purpose.prefix(), now, expires)?;
    let mut header = Header::new(Algorithm::HS256);
    header.kid = Some(kid);
    header.typ = Some(purpose.typ().into());
    let token = encode(
        &header,
        &Claims { jti, exp: expires },
        &EncodingKey::from_secret(&secret),
    )
    .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    Ok(token)
}

fn sign(db: &mut Connection, user: Uuid, now: i64, ttl: Duration) -> rusqlite::Result<String> {
    let expires = now + ttl.as_secs() as i64;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let token = sign_token(&tx, Purpose::Session, Uuid::new_v4(), now, expires)?;
    tx.execute(
        "INSERT INTO expiring(kind,id,payload,expires) VALUES ('session',?1,?2,?3)",
        params![
            fingerprint(token.as_bytes()).as_bytes(),
            serde_json::to_vec(&user).expect("UUID serializes"),
            expires
        ],
    )?;
    tx.commit()?;
    Ok(token)
}

impl ExpiryStore {
    pub(crate) async fn issue_session(
        &self,
        user: Uuid,
        ttl: Duration,
    ) -> Result<String, StatusCode> {
        self.run(move |db| {
            let now = db.query_row("SELECT unixepoch()", [], |row| row.get(0))?;
            sign(db, user, now, ttl)
        })
        .await
    }

    pub(in crate::auth) async fn issue_confirmation(
        &self,
        request: Uuid,
        confirmation: Confirmation,
        ttl: Duration,
    ) -> Result<String, StatusCode> {
        let payload = serde_json::to_vec(&confirmation).map_err(|_| INTERNAL)?;
        self.run(move |db|{
            let tx=db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let now:i64=tx.query_row("SELECT unixepoch()",[],|r|r.get(0))?;
            let expires=now+ttl.as_secs() as i64;
            let inserted=tx.execute(
                "INSERT INTO expiring(kind,id,payload,expires) SELECT 'confirmation',?1,?2,?3
                 WHERE (SELECT count(*) FROM expiring WHERE kind='confirmation' AND expires>unixepoch('subsec'))<64",
                 params![request.as_bytes(),payload,expires])?;
            if inserted==0{return Ok(None)}
            let token=sign_token(&tx,Purpose::Confirmation,request,now,expires)?;
            tx.commit()?;
            Ok(Some(token))
        }).await?.ok_or(StatusCode::TOO_MANY_REQUESTS)
    }

    pub(in crate::auth) async fn verify_confirmation(
        &self,
        token: &str,
        request: Uuid,
    ) -> Result<bool, StatusCode> {
        Ok(self.validate_token(token, Purpose::Confirmation).await? == Some(request))
    }

    async fn verify(&self, token: &str) -> Result<bool, StatusCode> {
        Ok(self
            .validate_token(token, Purpose::Session)
            .await?
            .is_some())
    }

    async fn validate_token(
        &self,
        token: &str,
        purpose: Purpose,
    ) -> Result<Option<Uuid>, StatusCode> {
        if token.len() > 512 {
            return Ok(None);
        }
        let Ok(header) = decode_header(token) else {
            return Ok(None);
        };
        let Some(kid) = header.kid else {
            return Ok(None);
        };
        if header.alg != Algorithm::HS256
            || kid.len() != 7
            || header.typ.as_deref() != Some(purpose.typ())
            || !kid.starts_with(purpose.prefix())
            || !kid[1..].bytes().all(|b| b.is_ascii_digit())
        {
            return Ok(None);
        }
        let secret: Option<[u8; 32]> = self
            .run(move |db| {
                db.query_row(
                    "SELECT secret FROM session_keys WHERE kid=?1 AND retain_until>unixepoch()",
                    [kid],
                    |row| row.get(0),
                )
                .optional()
            })
            .await?;
        let Some(secret) = secret else {
            return Ok(None);
        };
        let mut validation = Validation::new(Algorithm::HS256);
        validation.leeway = 0;
        Ok(
            decode::<Claims>(token, &DecodingKey::from_secret(&secret), &validation)
                .ok()
                .map(|data| data.claims.jti),
        )
    }

    pub(crate) async fn lookup(
        &self,
        headers: &HeaderMap,
        cookie_name: &str,
    ) -> Result<Option<(Uuid, Uuid)>, StatusCode> {
        let mut values = headers
            .get_all("cookie")
            .iter()
            .filter_map(|line| line.to_str().ok())
            .flat_map(|line| line.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .filter_map(|(name, value)| (name == cookie_name).then_some(value));
        let Some(token) = values.next() else {
            return Ok(None);
        };
        // Decide ambiguity before validating either credential. A stale or
        // malformed session cookie must never trigger fallback to a bearer.
        if headers.get_all("authorization").iter().any(|value| {
            value
                .as_bytes()
                .split(u8::is_ascii_whitespace)
                .find(|part| !part.is_empty())
                .is_some_and(|scheme| scheme.eq_ignore_ascii_case(b"bearer"))
        }) {
            return Err(StatusCode::BAD_REQUEST);
        }
        if values.next().is_some() || !self.verify(token).await? {
            return Ok(None);
        }
        let key = fingerprint(token.as_bytes());
        Ok(self.session(key).await?.map(|user| (key, user)))
    }
}

#[cfg(test)]
mod tests {
    use super::super::Kind;
    use super::*;

    fn cookie(token: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            "cookie",
            format!("other=x; session={token}").parse().unwrap(),
        );
        headers
    }

    #[tokio::test]
    async fn confirmation_is_signed_and_bound_to_its_request_and_purpose() {
        let store = ExpiryStore::memory();
        let request = Uuid::new_v4();
        let ttl = Duration::from_secs(600);
        let code = store
            .issue_confirmation(
                request,
                Confirmation {
                    address: "demo@example.test".into(),
                    session: None,
                },
                ttl,
            )
            .await
            .unwrap();
        assert!(store.verify_confirmation(&code, request).await.unwrap());
        assert!(!store
            .verify_confirmation(&code, Uuid::new_v4())
            .await
            .unwrap());
        assert!(!store.verify(&code).await.unwrap());
        let session = store.issue_session(request, ttl).await.unwrap();
        assert!(!store.verify_confirmation(&session, request).await.unwrap());
        let mut changed = code.clone();
        let i = changed.rfind('.').unwrap() + 1;
        let replacement = if changed.as_bytes()[i] == b'A' {
            "B"
        } else {
            "A"
        };
        changed.replace_range(i..i + 1, replacement);
        assert!(!store.verify_confirmation(&changed, request).await.unwrap());
    }

    #[tokio::test]
    async fn rotation_overlaps_and_cleanup_retires_only_unused_months() {
        let store = ExpiryStore::memory();
        let user = Uuid::nil();
        let (old, new, second) = store
            .run(move |db| {
                let boundary: i64 =
                    db.query_row("SELECT unixepoch('now','start of month')", [], |row| {
                        row.get(0)
                    })?;
                let ttl = Duration::from_secs(40 * 86400);
                let old = sign(db, user, boundary - 1, ttl)?;
                let new = sign(db, user, boundary, ttl)?;
                let second = sign(db, user, boundary + 1, Duration::from_secs(60))?;
                Ok((old, new, second))
            })
            .await
            .unwrap();
        let kid = |token: &str| decode_header(token).unwrap().kid.unwrap();
        assert_ne!(kid(&old), kid(&new));
        assert_eq!(kid(&new), kid(&second));
        store.purge_expired().await.unwrap();
        for token in [&old, &new] {
            assert_eq!(
                store
                    .lookup(&cookie(token), "session")
                    .await
                    .unwrap()
                    .unwrap()
                    .1,
                user
            );
        }
        let retired = kid(&old);
        store
            .run(move |db| {
                db.execute(
                    "UPDATE session_keys SET retain_until=0 WHERE kid=?1",
                    [retired],
                )
            })
            .await
            .unwrap();
        store.purge_expired().await.unwrap();
        assert_eq!(
            store
                .run(
                    |db| db.query_row("SELECT count(*) FROM session_keys", [], |row| row
                        .get::<_, i64>(0))
                )
                .await
                .unwrap(),
            1
        );
        assert!(!store.verify(&old).await.unwrap());
        assert!(store.verify(&new).await.unwrap());
    }

    #[tokio::test]
    async fn workers_share_signatures_and_revocation() {
        let path = std::env::temp_dir().join(format!("{}.sqlite3", Uuid::new_v4()));
        let a = ExpiryStore::open(path.clone()).await.unwrap();
        let b = ExpiryStore::open(path.clone()).await.unwrap();
        let ttl = Duration::from_secs(60);
        let id = Uuid::new_v4();
        let (first, second) = tokio::join!(a.issue_session(id, ttl), b.issue_session(id, ttl));
        let token = first.unwrap();
        assert!(a.verify(&second.unwrap()).await.unwrap());
        let (key, user) = b.lookup(&cookie(&token), "session").await.unwrap().unwrap();
        assert_eq!(user, id);
        let mut changed = token.clone();
        let i = changed.rfind('.').unwrap() + 1;
        let replacement = if changed.as_bytes()[i] == b'A' {
            "B"
        } else {
            "A"
        };
        changed.replace_range(i..i + 1, replacement);
        assert!(!b.verify(&changed).await.unwrap());
        b.take::<Uuid>(Kind::Session, key).await.unwrap();
        assert!(a
            .lookup(&cookie(&token), "session")
            .await
            .unwrap()
            .is_none());
        drop((a, b));
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn rejects_bearer_headers_and_ambiguous_cookies() {
        let store = ExpiryStore::memory();
        let token = store
            .issue_session(Uuid::nil(), Duration::from_secs(60))
            .await
            .unwrap();
        let mut headers = HeaderMap::new();
        headers.insert("authorization", format!("Bearer {token}").parse().unwrap());
        assert!(store.lookup(&headers, "session").await.unwrap().is_none());
        headers.insert("cookie", "unrelated=value".parse().unwrap());
        assert!(store.lookup(&headers, "session").await.unwrap().is_none());
        headers.append("cookie", format!("session={token}").parse().unwrap());
        assert_eq!(
            store.lookup(&headers, "session").await,
            Err(StatusCode::BAD_REQUEST)
        );
        headers.insert("authorization", "bEaReR invalid".parse().unwrap());
        headers.insert("cookie", "session=expired".parse().unwrap());
        assert_eq!(
            store.lookup(&headers, "session").await,
            Err(StatusCode::BAD_REQUEST)
        );
        headers.remove("authorization");
        headers.insert(
            "cookie",
            format!("session={token}; session=other").parse().unwrap(),
        );
        assert!(store.lookup(&headers, "session").await.unwrap().is_none());
    }
}
