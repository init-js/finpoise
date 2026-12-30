use chrono::{DateTime, Utc};
use finpoise_market::catalogue::{Catalogue, Error, Feed, HttpTransport, Result};
use proptest::prelude::*;
use rusqlite::Connection;
use std::cell::RefCell;
use tempfile::TempDir;

const TO: &str = include_str!("../../../fixtures/market/eodhd/TO.json");

const V: &str = include_str!("../../../fixtures/market/eodhd/V.json");

const US: &str = include_str!("../../../fixtures/market/eodhd/US.json");

struct Mock<'a> {
    calls: RefCell<Vec<Feed>>,
    to: &'a str,
    venture_status: u16,
}

impl Default for Mock<'_> {
    fn default() -> Self {
        Self {
            calls: RefCell::default(),
            to: TO,
            venture_status: 200,
        }
    }
}

impl HttpTransport for Mock<'_> {
    fn get(&self, feed: Feed) -> Result<(u16, Vec<u8>)> {
        self.calls.borrow_mut().push(feed);
        let (status, body) = match feed {
            Feed::Toronto => (200, self.to),
            Feed::Venture => (self.venture_status, V),
            Feed::Us => (200, US),
        };
        Ok((status, body.as_bytes().to_vec()))
    }
}

fn at() -> DateTime<Utc> {
    "2025-01-01T00:00:00Z".parse().unwrap()
}

fn writer(dir: &TempDir) -> Catalogue {
    Catalogue::writer(&dir.path().join("market"), &dir.path().join("cache")).unwrap()
}

fn id(dir: &TempDir) -> i64 {
    Connection::open(dir.path().join("market"))
        .unwrap()
        .query_row("SELECT id FROM listings WHERE alias='DEMO.TO'", [], |r| {
            r.get(0)
        })
        .unwrap()
}

#[test]
fn replay_and_search_are_offline_and_reproducible() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = writer(&dir);
    let mock = Mock::default();
    assert!(matches!(
        db.rebuild(&Feed::ALL, None, at()),
        Err(Error::Missing("TO"))
    ));
    db.rebuild(&Feed::ALL, Some(&mock), at()).unwrap();
    let original = id(&dir);
    db.rebuild(&Feed::ALL, None, at() + chrono::Duration::days(1))
        .unwrap();
    assert_eq!(id(&dir), original);
    drop(db);
    let db = Catalogue::read(&dir.path().join("market")).unwrap();
    let statuses = db.status().unwrap();
    assert_eq!(statuses.len(), 5);
    assert!(statuses
        .iter()
        .all(|s| s.fetched == "2025-01-01T00:00:00Z" && s.fetched != s.rebuilt));
    let find = |q| db.search(q, None, None, 10).unwrap();
    let results = find("demo");
    assert_eq!(results.len(), 3);
    assert_eq!(results[0].exchange, "TSX");
    assert_eq!(find("demo-u.to")[0].symbol, "DEMO.U");
    assert_eq!(find("DEMO.U")[0].currency, "USD");
    assert_eq!(find("realty")[0].symbol, "TEST.UN");
    assert_eq!(find("test.pr")[0].symbol, "TEST.PR.A");
    assert_eq!(
        db.search("demo", Some("tsx"), Some("usd"), 1).unwrap()[0].alias,
        "DEMO-U.TO"
    );
    assert!(find("ignored").is_empty());
    assert!(find("%").is_empty());
    assert_eq!(*mock.calls.borrow(), Feed::ALL);
}

#[test]
fn failed_second_feed_rolls_back_cache_and_catalogue_without_retry() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = writer(&dir);
    db.rebuild(&Feed::ALL, Some(&Mock::default()), at())
        .unwrap();
    let renamed = TO.replace("Synthetic", "Renamed");
    for status in [401, 429, 500] {
        let mock = Mock {
            to: &renamed,
            venture_status: status,
            ..Mock::default()
        };
        assert!(
            matches!(db.rebuild(&Feed::ALL,Some(&mock),at()),Err(Error::Http("V",n)) if n==status)
        );
        assert_eq!(*mock.calls.borrow(), [Feed::Toronto, Feed::Venture]);
        assert!(db.search("renamed", None, None, 10).unwrap().is_empty());
        db.rebuild(&Feed::ALL, None, at()).unwrap();
        assert!(db.search("renamed", None, None, 10).unwrap().is_empty());
    }
}

#[test]
fn invalid_directories_never_replace_a_valid_cache() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = writer(&dir);
    let feeds = [Feed::Toronto];
    db.rebuild(&feeds, Some(&Mock::default()), at()).unwrap();
    let rows: Vec<serde_json::Value> = serde_json::from_str(TO).unwrap();
    for input in [
        "bad".into(),
        "[]".into(),
        TO.replace("DEMO-U", "DEMO"),
        TO.replace("CAD", ""),
        TO.replace("Currency", "Missing"),
        serde_json::to_string(&rows[..1]).unwrap(),
    ] {
        let mock = Mock {
            to: &input,
            ..Mock::default()
        };
        assert!(db.rebuild(&feeds, Some(&mock), at()).is_err());
        db.rebuild(&feeds, None, at()).unwrap();
        assert_eq!(db.status().unwrap()[0].active, 4);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(12))]
    #[test]
    fn name_changes_and_order_never_change_ids(name in "[A-Z]{1,16}", offset in 0usize..4){
        let dir=tempfile::tempdir().unwrap();
        let mut db=writer(&dir);
        let feeds=[Feed::Toronto];
        db.rebuild(&feeds,Some(&Mock::default()),at()).unwrap();
        let before=id(&dir);
        let mut rows:Vec<serde_json::Value>=serde_json::from_str(TO).unwrap();
        rows[0]["Name"]=name.clone().into();
        rows.rotate_left(offset);
        let json=serde_json::to_string(&rows).unwrap();
        let mock=Mock{to:&json,..Mock::default()};
        db.rebuild(&feeds,Some(&mock),at()).unwrap();
        prop_assert_eq!(before,id(&dir));
        prop_assert_eq!(&db.search("demo.to",None,None,1).unwrap()[0].name,&name);
    }
}

#[test]
fn normalize_provider_name_whitespace_but_reject_blank_or_unsafe_names() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = writer(&dir);
    let mut rows: Vec<serde_json::Value> = serde_json::from_str(TO).unwrap();
    for name in ["  Synthetic\tTrust\r\n", " \t\n", "bad\u{1b}name"] {
        rows[0]["Name"] = name.into();
        let raw = serde_json::to_string(&rows).unwrap();
        let mock = Mock {
            to: &raw,
            ..Mock::default()
        };
        let result = db.rebuild(&[Feed::Toronto], Some(&mock), at());
        assert_eq!(result.is_ok(), name.contains("Synthetic"));
        assert_eq!(
            db.search("DEMO.TO", None, None, 1).unwrap()[0].name,
            "Synthetic Trust"
        );
    }
}

#[test]
fn missing_security_is_retained_and_can_be_reactivated() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = writer(&dir);
    let feeds = [Feed::Toronto];
    db.rebuild(&feeds, Some(&Mock::default()), at()).unwrap();
    let previous = id(&dir);
    let changed = TO.replace("\"DEMO\"", "\"NEW\"");
    let mock = Mock {
        to: &changed,
        ..Mock::default()
    };
    db.rebuild(&feeds, Some(&mock), at()).unwrap();
    assert_eq!(id(&dir), previous);
    assert_eq!(db.status().unwrap()[0].inactive, 1);
    assert!(db.search("DEMO.TO", None, None, 5).unwrap().is_empty());
    db.rebuild(&feeds, Some(&Mock::default()), at()).unwrap();
    assert_eq!(id(&dir), previous);
    assert_eq!(db.search("DEMO.TO", None, None, 5).unwrap().len(), 1);
}

#[test]
fn upgrade_preserves_listing_ids_and_security_types() {
    let dir = tempfile::tempdir().unwrap();
    writer(&dir)
        .rebuild(&Feed::ALL, Some(&Mock::default()), at())
        .unwrap();
    let before = id(&dir);
    let path = dir.path().join("market");
    Connection::open(&path)
        .unwrap()
        .execute_batch("ALTER TABLE listings RENAME COLUMN security_type TO kind")
        .unwrap();
    assert!(matches!(Catalogue::read(&path), Err(Error::NeedsMigration)));
    drop(writer(&dir));
    let db = Catalogue::read(&path).unwrap();
    assert_eq!(
        db.search("DEMO.TO", None, None, 1).unwrap()[0].security_type,
        "ETF"
    );
    assert_eq!(id(&dir), before);
}
