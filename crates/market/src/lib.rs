//! Market observations and a shared, offline-searchable listing catalogue.

pub mod catalogue;

use chrono::NaiveDate;
use finpoise_finance::{Currency, MarketReader, PriceObservation, RateObservation};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ObservationBook {
    pub prices: Vec<PriceObservation>,
    pub rates: Vec<RateObservation>,
}

impl MarketReader for ObservationBook {
    fn price_at(
        &self,
        ticker: &str,
        currency: Currency,
        cutoff: NaiveDate,
    ) -> Option<PriceObservation> {
        self.prices
            .iter()
            .filter(|p| {
                p.ticker == ticker
                    && p.currency == currency
                    && p.observed_on <= cutoff
                    && p.price > Decimal::ZERO
            })
            .max_by(|a, b| {
                (a.observed_on, &a.source, &a.id, a.price).cmp(&(
                    b.observed_on,
                    &b.source,
                    &b.id,
                    b.price,
                ))
            })
            .cloned()
    }

    fn rate_at(&self, from: Currency, to: Currency, cutoff: NaiveDate) -> Option<RateObservation> {
        self.rates
            .iter()
            .filter(|r| {
                r.from == from && r.to == to && r.observed_on <= cutoff && r.rate > Decimal::ZERO
            })
            .max_by(|a, b| {
                (a.observed_on, &a.source, &a.id, a.rate).cmp(&(
                    b.observed_on,
                    &b.source,
                    &b.id,
                    b.rate,
                ))
            })
            .cloned()
    }
}
