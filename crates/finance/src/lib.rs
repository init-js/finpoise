//! Pure, reproducible financial domain and valuation. No I/O or system clock.
use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Currency {
    CAD,
    USD,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValuationMethod {
    Quote,
    FaceValue,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Instrument {
    #[serde(default)]
    pub origin: InstrumentOrigin,
    pub ticker: String,
    pub name: String,
    pub currency: Currency,
    pub class: String,
    pub method: ValuationMethod,
}

/// Quote and position keys are distinct from symbols for new instruments.
/// Legacy fixtures use their original ticker as the key.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "snake_case")]
pub enum InstrumentOrigin {
    #[default]
    Fixture,
    Catalogue {
        id: String,
        exchange: String,
        alias: String,
        security_type: String,
    },
    Custom {
        id: String,
        exchange: String,
        security_type: String,
    },
}

impl Instrument {
    pub fn id(&self) -> &str {
        match &self.origin {
            InstrumentOrigin::Fixture => &self.ticker,
            InstrumentOrigin::Catalogue { id, .. } | InstrumentOrigin::Custom { id, .. } => id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub id: String,
    pub name: String,
    pub provider: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position {
    pub account_id: String,
    pub ticker: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub quantity: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Portfolio {
    pub id: String,
    pub name: String,
    pub reporting_currency: Currency,
    pub instruments: Vec<Instrument>,
    pub accounts: Vec<Account>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoldingsSnapshot {
    pub observed_on: NaiveDate,
    pub source: String,
    pub positions: Vec<Position>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriceObservation {
    pub id: String,
    pub ticker: String,
    pub currency: Currency,
    pub observed_on: NaiveDate,
    pub source: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub price: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RateObservation {
    pub id: String,
    pub from: Currency,
    pub to: Currency,
    pub observed_on: NaiveDate,
    pub source: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub rate: Decimal,
}

pub trait MarketReader {
    fn price_at(
        &self,
        ticker: &str,
        currency: Currency,
        cutoff: NaiveDate,
    ) -> Option<PriceObservation>;

    fn rate_at(&self, from: Currency, to: Currency, cutoff: NaiveDate) -> Option<RateObservation>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValuedPosition {
    pub position: Position,
    pub instrument: Instrument,
    pub account: Account,
    pub price: Option<PriceObservation>,
    pub fx: Option<RateObservation>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub value: Option<Decimal>,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Allocation {
    pub id: String,
    pub label: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub priced_total: Decimal,
    pub unpriced: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Breakdowns {
    pub class: Vec<Allocation>,
    pub account: Vec<Allocation>,
    pub provider: Vec<Allocation>,
    pub instrument: Vec<Allocation>,
    pub currency: Vec<Allocation>,
}

fn group_by(
    positions: &[ValuedPosition],
    key: impl Fn(&ValuedPosition) -> (&str, &str),
) -> Result<Vec<Allocation>, ValuationError> {
    let mut groups = BTreeMap::new();
    for p in positions {
        let (id, label) = key(p);
        let group = groups.entry(id).or_insert_with(|| Allocation {
            id: id.into(),
            label: label.into(),
            priced_total: Decimal::ZERO,
            unpriced: 0,
        });
        if let Some(value) = p.value {
            group.priced_total = group
                .priced_total
                .checked_add(value)
                .ok_or(ValuationError::Overflow)?;
        } else {
            group.unpriced += 1;
        }
    }
    let mut rows: Vec<_> = groups.into_values().collect();
    rows.sort_by_key(|g| std::cmp::Reverse(g.priced_total));
    Ok(rows)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Valuation {
    pub portfolio_id: String,
    pub portfolio_name: String,
    pub reporting_currency: Currency,
    pub valuation_on: NaiveDate,
    pub holdings_on: NaiveDate,
    pub holdings_source: String,
    pub complete: bool,
    #[serde(with = "rust_decimal::serde::str")]
    pub priced_total: Decimal,
    pub breakdowns: Breakdowns,
    pub positions: Vec<ValuedPosition>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ValuationError {
    #[error("duplicate instrument or account identifier")]
    DuplicateId,
    #[error("unknown account or ticker: {0}")]
    UnknownId(String),
    #[error("holdings snapshot is newer than valuation date")]
    FutureHoldings,
    #[error("financial arithmetic overflow")]
    Overflow,
}

pub fn value_portfolio(
    portfolio: &Portfolio,
    holdings: &HoldingsSnapshot,
    market: &impl MarketReader,
    cutoff: NaiveDate,
) -> Result<Valuation, ValuationError> {
    if holdings.observed_on > cutoff {
        return Err(ValuationError::FutureHoldings);
    }
    let instruments: BTreeMap<_, _> = portfolio.instruments.iter().map(|i| (i.id(), i)).collect();
    let accounts: BTreeMap<_, _> = portfolio
        .accounts
        .iter()
        .map(|a| (a.id.as_str(), a))
        .collect();
    if instruments.len() != portfolio.instruments.len()
        || accounts.len() != portfolio.accounts.len()
    {
        return Err(ValuationError::DuplicateId);
    }
    let mut positions = holdings.positions.clone();
    // Deterministic ordering, also when input rows arrive in a different order.
    positions.sort_by(|a, b| {
        (&a.account_id, &a.ticker, a.quantity).cmp(&(&b.account_id, &b.ticker, b.quantity))
    });
    let mut output = Vec::new();
    let mut total = Decimal::ZERO;
    for position in positions {
        let instrument = (**instruments
            .get(position.ticker.as_str())
            .ok_or_else(|| ValuationError::UnknownId(position.ticker.clone()))?)
        .clone();
        let account = (**accounts
            .get(position.account_id.as_str())
            .ok_or_else(|| ValuationError::UnknownId(position.account_id.clone()))?)
        .clone();
        let price = match instrument.method {
            ValuationMethod::FaceValue => Some(PriceObservation {
                id: format!("face:{}", instrument.id()),
                ticker: instrument.id().into(),
                currency: instrument.currency,
                observed_on: holdings.observed_on,
                source: "Face value".into(),
                price: Decimal::ONE,
            }),
            ValuationMethod::Quote => market
                .price_at(instrument.id(), instrument.currency, cutoff)
                .filter(|q| {
                    q.ticker == instrument.id()
                        && q.currency == instrument.currency
                        && q.observed_on <= cutoff
                        && q.price > Decimal::ZERO
                }),
        };
        let fx = if instrument.currency == portfolio.reporting_currency {
            Some(RateObservation {
                id: "identity".into(),
                from: instrument.currency,
                to: portfolio.reporting_currency,
                observed_on: cutoff,
                source: "Same currency".into(),
                rate: Decimal::ONE,
            })
        } else {
            market
                .rate_at(instrument.currency, portfolio.reporting_currency, cutoff)
                .filter(|r| {
                    r.from == instrument.currency
                        && r.to == portfolio.reporting_currency
                        && r.observed_on <= cutoff
                        && r.rate > Decimal::ZERO
                })
        };
        let (value, warning) = match (&price, &fx) {
            (Some(p), Some(r)) => {
                let value = position
                    .quantity
                    .checked_mul(p.price)
                    .and_then(|v| v.checked_mul(r.rate))
                    .ok_or(ValuationError::Overflow)?;
                total = total.checked_add(value).ok_or(ValuationError::Overflow)?;
                (Some(value), None)
            }
            (None, _) => (None, Some("Missing or invalid price".into())),
            (_, None) => (None, Some("Missing or invalid FX rate".into())),
        };
        output.push(ValuedPosition {
            position,
            instrument,
            account,
            price,
            fx,
            value,
            warning,
        });
    }
    Ok(Valuation {
        portfolio_id: portfolio.id.clone(),
        portfolio_name: portfolio.name.clone(),
        reporting_currency: portfolio.reporting_currency,
        valuation_on: cutoff,
        holdings_on: holdings.observed_on,
        holdings_source: holdings.source.clone(),
        complete: output.iter().all(|p| p.value.is_some()),
        priced_total: total,
        breakdowns: Breakdowns {
            class: group_by(&output, |p| (&p.instrument.class, &p.instrument.class))?,
            account: group_by(&output, |p| (&p.account.id, &p.account.name))?,
            provider: group_by(&output, |p| (&p.account.provider, &p.account.provider))?,
            instrument: group_by(&output, |p| (p.instrument.id(), &p.instrument.ticker))?,
            currency: group_by(&output, |p| {
                let code = match p.instrument.currency {
                    Currency::CAD => "CAD",
                    Currency::USD => "USD",
                };
                (code, code)
            })?,
        },
        positions: output,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    struct EmptyMarket;

    impl MarketReader for EmptyMarket {
        fn price_at(&self, _: &str, _: Currency, _: NaiveDate) -> Option<PriceObservation> {
            None
        }

        fn rate_at(&self, _: Currency, _: Currency, _: NaiveDate) -> Option<RateObservation> {
            None
        }
    }

    fn date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2025, 1, 5).unwrap()
    }

    fn portfolio() -> Portfolio {
        Portfolio {
            id: "test".into(),
            name: "Test".into(),
            reporting_currency: Currency::CAD,
            accounts: vec![Account {
                id: "a".into(),
                name: "A".into(),
                provider: "Fixture".into(),
            }],
            instruments: vec![Instrument {
                origin: InstrumentOrigin::Fixture,
                ticker: "cash".into(),
                name: "Cash".into(),
                currency: Currency::CAD,
                class: "Liquidity".into(),
                method: ValuationMethod::FaceValue,
            }],
        }
    }

    fn snapshot(amounts: &[i64]) -> HoldingsSnapshot {
        HoldingsSnapshot {
            observed_on: date(),
            source: "Fixture".into(),
            positions: amounts
                .iter()
                .map(|q| Position {
                    account_id: "a".into(),
                    ticker: "cash".into(),
                    quantity: Decimal::new(*q, 2),
                })
                .collect(),
        }
    }

    proptest! {
        #[test]
        fn account_totals_reconcile(a in -1_000_000i64..1_000_000, b in -1_000_000i64..1_000_000) {
            let mut p = portfolio();
            p.accounts.push(Account { id: "b".into(), ..p.accounts[0].clone() });
            let mut holdings = snapshot(&[a,b]);
            holdings.positions[1].account_id = "b".into();
            let v = value_portfolio(&p, &holdings, &EmptyMarket, date()).unwrap();
            prop_assert_eq!(v.breakdowns.account.len(), 2);
            prop_assert_eq!(v.breakdowns.account.iter().map(|g| g.priced_total).sum::<Decimal>(), v.priced_total);
            prop_assert_eq!(v.breakdowns.provider[0].priced_total, v.priced_total);
        }

        #[test]
        fn split_and_permutation_conserve_value(a in -1_000_000i64..1_000_000, b in -1_000_000i64..1_000_000) {
            let p = portfolio();
            let first = value_portfolio(&p, &snapshot(&[a, b]), &EmptyMarket, date()).unwrap();
            let reverse = value_portfolio(&p, &snapshot(&[b, a]), &EmptyMarket, date()).unwrap();
            let merged = value_portfolio(&p, &snapshot(&[a+b]), &EmptyMarket, date()).unwrap();
            prop_assert_eq!(first.priced_total, merged.priced_total);
            prop_assert_eq!(first, reverse);
        }
    }
}
