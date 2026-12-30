use finpoise_web::{
    demo,
    inventory::{Action, Edit},
    storage::{Error, Store},
};
use rusqlite::Connection;
use std::fs;
use tempfile::TempDir;
use uuid::Uuid;

const ALICE: Uuid = Uuid::from_u128(1);

const BOB: Uuid = Uuid::from_u128(2);

const PRIVATE: &str = "Synthetic maple savings";

fn add(name: &str) -> Edit {
    Edit {
        index: 0,
        revision: 0,
        action: Action::AddAccount {
            name: name.into(),
            provider: "Synthetic".into(),
        },
    }
}

async fn open(root: &TempDir) -> Result<Store, Error> {
    Store::open(
        root.path().into(),
        root.path().join("master"),
        demo().unwrap(),
    )
    .await
}

fn database(root: &TempDir) -> Connection {
    Connection::open(root.path().join("portfolio.sqlite3")).unwrap()
}

fn bytes(db: &Connection) -> Vec<u8> {
    db.query_row(
        "SELECT ciphertext FROM snapshots WHERE owner=? AND idx=0",
        [ALICE.to_string()],
        |r| r.get(0),
    )
    .unwrap()
}

#[tokio::test]
async fn restart_backup_restore_and_rotation_preserve_snapshots() {
    let root = tempfile::tempdir().unwrap();
    let store = open(&root).await.unwrap();
    let first = store.edit(ALICE, add(PRIVATE)).await.unwrap();
    let copy = store
        .edit(
            ALICE,
            Edit {
                index: 0,
                revision: 1,
                action: Action::Copy {
                    date: first.dates[0].succ_opt().unwrap(),
                },
            },
        )
        .await
        .unwrap();
    store.edit(BOB, add("Other")).await.unwrap();
    drop(store);
    let backup = tempfile::tempdir().unwrap();
    for file in ["portfolio.sqlite3", "master"] {
        fs::copy(root.path().join(file), backup.path().join(file)).unwrap();
    }
    let disk = fs::read(root.path().join("portfolio.sqlite3")).unwrap();
    assert!(!disk.windows(PRIVATE.len()).any(|w| w == PRIVATE.as_bytes()));
    let restored = open(&backup).await.unwrap();
    assert_eq!(
        restored.view(ALICE, None).await.unwrap().valuation,
        copy.valuation
    );
    let store = open(&root).await.unwrap();
    let before = bytes(&database(&root));
    let next = root.path().join("next");
    store.rotate_master_key(next.clone()).await.unwrap();
    assert_eq!(bytes(&database(&root)), before);
    assert!(open(&root).await.is_err());
    let rotated = Store::open(root.path().into(), next, demo().unwrap())
        .await
        .unwrap();
    assert_eq!(
        rotated.view(ALICE, Some(0)).await.unwrap().portfolio,
        first.portfolio
    );
    assert_eq!(
        rotated
            .view(BOB, None)
            .await
            .unwrap()
            .portfolio
            .accounts
            .last()
            .unwrap()
            .name,
        "Other"
    );
    fs::remove_file(backup.path().join("master")).unwrap();
    assert!(open(&backup).await.is_err());
    assert!(!backup.path().join("master").exists());
}

#[tokio::test]
async fn independent_workers_reject_conflicting_edits() {
    let root = tempfile::tempdir().unwrap();
    let a = open(&root).await.unwrap();
    let b = open(&root).await.unwrap();
    let (one, two) = tokio::join!(a.edit(ALICE, add("One")), b.edit(ALICE, add("Two")));
    assert!(matches!(
        (one, two),
        (Ok(_), Err(Error::Conflict)) | (Err(Error::Conflict), Ok(_))
    ));
    assert_eq!(b.view(ALICE, None).await.unwrap().revision, 1);
    assert_eq!(a.view(BOB, None).await.unwrap().revision, 0);
}

#[tokio::test]
async fn tampering_fails_closed() {
    for change in [
        "header=json_set(header,'$.date','2025-02-01')",
        "header=json_set(header,'$.algorithm','unknown')",
        "header=json_set(header,'$.revision',42)",
        "nonce=randomblob(12)",
        "ciphertext=zeroblob(length(ciphertext))",
        "ciphertext=x'01'",
        "ciphertext=(SELECT ciphertext FROM snapshots WHERE owner<>?1)",
    ] {
        let root = tempfile::tempdir().unwrap();
        let store = open(&root).await.unwrap();
        store.edit(ALICE, add(PRIVATE)).await.unwrap();
        store.view(BOB, None).await.unwrap();
        database(&root)
            .execute(
                &format!("UPDATE snapshots SET {change} WHERE owner=?1"),
                [ALICE.to_string()],
            )
            .unwrap();
        assert!(store.view(ALICE, None).await.is_err(), "{change}");
        assert!(store.view(BOB, None).await.is_ok());
    }
}

#[tokio::test]
async fn each_edit_uses_a_fresh_nonce_and_preserves_other_snapshots() {
    let root = tempfile::tempdir().unwrap();
    let store = open(&root).await.unwrap();
    let initial = store.view(ALICE, None).await.unwrap();
    let db = database(&root);
    let nonce = || {
        db.query_row("SELECT nonce FROM snapshots WHERE idx=0", [], |r| {
            r.get::<_, [u8; 12]>(0)
        })
        .unwrap()
    };
    let before = nonce();
    store.edit(ALICE, add(PRIVATE)).await.unwrap();
    assert_ne!(before, nonce());
    let original = bytes(&db);
    store
        .edit(
            ALICE,
            Edit {
                index: 0,
                revision: 1,
                action: Action::Copy {
                    date: initial.dates[0],
                },
            },
        )
        .await
        .unwrap();
    assert_eq!(original, bytes(&db));
    let mut edit = add("Historical edit");
    edit.revision = 2;
    store.edit(ALICE, edit).await.unwrap();
    let latest = store.view(ALICE, None).await.unwrap();
    assert_eq!(latest.revision, 3);
    assert_eq!(latest.index, 1);
    assert_eq!(latest.portfolio.accounts.last().unwrap().name, PRIVATE);
}

#[tokio::test]
async fn private_instruments_survive_restart_without_colliding_with_existing_tickers() {
    use rust_decimal::Decimal;
    use serde_json::json;
    let root = tempfile::tempdir().unwrap();
    let store = open(&root).await.unwrap();
    let date = demo().unwrap().valuation_on;
    store
        .edit(
            ALICE,
            Edit {
                index: 0,
                revision: 0,
                action: Action::Copy { date },
            },
        )
        .await
        .unwrap();
    let create = |price: &str| {
        serde_json::from_value::<Edit>(json!({
        "index":0,"revision":1,"action":"holding","account_id":"a1","quantity":"2.5","price":price,
        "selection":{"source":"custom","symbol":"DEMO-CA","name":PRIVATE,"currency":"CAD","exchange":"","security_type":"Private equity"}
    })).unwrap()
    };
    assert!(store.edit(ALICE, create("-1")).await.is_err());
    assert!(store.view(ALICE, None).await.unwrap().custom.is_empty());
    let first = store.edit(ALICE, create("4")).await.unwrap();
    assert_eq!(first.valuation.priced_total, Decimal::from(10010));
    let id = first.custom[0].id().to_owned();
    drop(store);
    let store = open(&root).await.unwrap();
    let latest = store.view(ALICE, None).await.unwrap();
    assert_eq!(latest.custom[0].id(), id);
    assert_eq!(latest.valuation.priced_total, Decimal::from(10000));
    assert!(store.view(BOB, None).await.unwrap().custom.is_empty());
    let reuse = |index, revision, account: &str, price: Option<&str>| {
        serde_json::from_value::<Edit>(json!({
        "index":index,"revision":revision,"action":"holding","account_id":account,"quantity":"1","price":price,
        "selection":{"source":"existing","id":id}
    })).unwrap()
    };
    assert!(store.edit(BOB, reuse(0, 0, "a1", None)).await.is_err());
    let updated = store
        .edit(ALICE, reuse(1, 2, "a1", Some("7.50")))
        .await
        .unwrap();
    assert_eq!(updated.valuation.priced_total, Decimal::new(100075, 1));
    assert!(store.edit(ALICE, reuse(1, 3, "a1", None)).await.is_err());
    let shared = store.edit(ALICE, reuse(1, 3, "a2", None)).await.unwrap();
    assert_eq!(shared.valuation.priced_total, Decimal::from(10015));
    assert_eq!(
        store.view(ALICE, Some(0)).await.unwrap().valuation,
        first.valuation
    );
    let disk = fs::read(root.path().join("portfolio.sqlite3")).unwrap();
    assert!(!disk.windows(PRIVATE.len()).any(|w| w == PRIVATE.as_bytes()));
    database(&root)
        .execute(
            "UPDATE instruments SET ciphertext=zeroblob(length(ciphertext))",
            [],
        )
        .unwrap();
    assert!(store.view(ALICE, None).await.is_err());
    assert!(store.view(BOB, None).await.is_ok());
}
