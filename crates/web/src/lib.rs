use chrono::NaiveDate;
use finpoise_finance::{HoldingsSnapshot, Portfolio};
use finpoise_market::ObservationBook;
use serde::{Deserialize, Serialize};

#[derive(Clone, Deserialize, Serialize)]
pub struct Demo {
    pub portfolio: Portfolio,
    pub holdings: HoldingsSnapshot,
    pub market: ObservationBook,
    pub valuation_on: NaiveDate,
}

pub fn demo() -> Result<Demo, serde_json::Error> {
    serde_json::from_str(include_str!("../../../fixtures/demo.json"))
}

pub mod inventory;
pub mod storage;
