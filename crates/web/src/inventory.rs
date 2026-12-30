//! Synthetic, fixture-based inventory. Snapshot indices are stable and append-only.
use crate::Demo;
use chrono::NaiveDate;
use finpoise_finance::{
    value_portfolio, Account, Currency, HoldingsSnapshot, Instrument, InstrumentOrigin, Portfolio,
    Position, PriceObservation, Valuation, ValuationMethod,
};
use finpoise_market::catalogue::Listing;
use finpoise_market::ObservationBook;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Snapshot {
    portfolio: Portfolio,
    holdings: HoldingsSnapshot,
    #[serde(default)]
    manual_prices: BTreeMap<String, PriceObservation>,
}

pub struct Inventory {
    snapshots: Vec<Snapshot>,
    custom: Vec<Instrument>,
    market: ObservationBook,
    revision: u64,
    next_account: usize,
}

#[derive(Serialize)]
pub struct View {
    pub revision: u64,
    pub dates: Vec<NaiveDate>,
    pub index: usize,
    pub portfolio: Portfolio,
    pub custom: Vec<Instrument>,
    #[serde(flatten)]
    pub valuation: Valuation,
}

#[derive(Deserialize)]
pub struct Edit {
    pub revision: u64,
    pub index: usize,
    #[serde(flatten)]
    pub action: Action,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    Copy {
        date: NaiveDate,
    },
    AddAccount {
        name: String,
        #[serde(default)]
        provider: String,
    },
    Holding {
        account_id: String,
        selection: Selection,
        quantity: String,
        price: Option<String>,
        #[serde(default)]
        editing: bool,
    },
    Set {
        account_id: String,
        ticker: String,
        quantity: String,
    },
    Remove {
        account_id: String,
        ticker: String,
    },
}

#[derive(Deserialize)]
#[serde(tag = "source", rename_all = "snake_case")]
pub enum Selection {
    Existing {
        id: String,
    },
    Catalogue {
        exchange: String,
        alias: String,
    },
    Custom {
        symbol: String,
        name: String,
        currency: Currency,
        exchange: String,
        security_type: String,
    },
    // Only the server can resolve a public listing or a private registry entry.
    #[serde(skip)]
    Resolved(Instrument),
}

pub fn listed(l: Listing) -> Result<Instrument, String> {
    let currency = match l.currency.as_str() {
        "CAD" => Currency::CAD,
        "USD" => Currency::USD,
        _ => return Err("Unsupported currency".into()),
    };
    Ok(Instrument {
        ticker: l.symbol,
        name: l.name,
        class: "Unclassified".into(),
        currency,
        method: ValuationMethod::Quote,
        origin: InstrumentOrigin::Catalogue {
            id: format!("eodhd:{}:{}", l.exchange, l.alias),
            exchange: l.exchange,
            alias: l.alias,
            security_type: l.security_type,
        },
    })
}

impl Selection {
    fn resolve(self, draft: &Snapshot, custom: &[Instrument]) -> Result<Instrument, String> {
        match self {
            Self::Existing { id } => draft
                .portfolio
                .instruments
                .iter()
                .chain(custom)
                .find(|i| i.id() == id)
                .cloned()
                .ok_or_else(|| "Unknown instrument".into()),
            Self::Resolved(i) => Ok(i),
            Self::Catalogue { .. } => Err("Choose an active listing.".into()),
            Self::Custom {
                symbol,
                name,
                exchange,
                security_type,
                currency,
            } => {
                for (field, value, max, required) in [
                    ("symbol", &symbol, 24, true),
                    ("name", &name, 120, true),
                    ("exchange", &exchange, 32, false),
                    ("security type", &security_type, 48, true),
                ] {
                    if (required && value.trim().is_empty())
                        || value.chars().count() > max
                        || value.chars().any(char::is_control)
                    {
                        return Err(format!("Invalid {field}."));
                    }
                }
                Ok(Instrument {
                    ticker: symbol.trim().to_uppercase(),
                    name: name.trim().into(),
                    currency,
                    class: "Unclassified".into(),
                    method: ValuationMethod::Quote,
                    origin: InstrumentOrigin::Custom {
                        id: format!("custom:{}", Uuid::new_v4()),
                        exchange: exchange.trim().to_uppercase(),
                        security_type: security_type.trim().into(),
                    },
                })
            }
        }
    }
}

impl Snapshot {
    fn holding(
        &mut self,
        account_id: String,
        instrument: &Instrument,
        quantity: String,
        price: Option<String>,
        editing: bool,
    ) -> Result<(), String> {
        let ticker = instrument.id().to_owned();
        let quantity = Decimal::from_str_exact(quantity.trim())
            .map_err(|_| "Enter a decimal quantity without commas.")?;
        let rows = &mut self.holdings.positions;
        let existing = rows
            .iter_mut()
            .find(|p| p.account_id == account_id && p.ticker == ticker);
        match (existing, editing) {
            (Some(p), true) => p.quantity = quantity,
            (None, false) => rows.push(Position {
                account_id,
                ticker: ticker.clone(),
                quantity,
            }),
            (Some(_), false) => {
                return Err("Already held in this account. Edit the existing holding.".into())
            }
            (None, true) => return Err("Unknown holding".into()),
        }
        if let Some(raw) = price {
            if matches!(instrument.origin, InstrumentOrigin::Fixture) {
                return Err("Fixture prices are fixed.".into());
            }
            let price = Decimal::from_str_exact(raw.trim())
                .ok()
                .filter(|p| *p > Decimal::ZERO)
                .ok_or("Enter a positive unit price.")?;
            self.manual_prices.insert(
                ticker.clone(),
                PriceObservation {
                    id: Uuid::new_v4().to_string(),
                    ticker: ticker.clone(),
                    currency: instrument.currency,
                    observed_on: self.holdings.observed_on,
                    source: "Manual".into(),
                    price,
                },
            );
        }
        if !self.portfolio.instruments.iter().any(|i| i.id() == ticker) {
            self.portfolio.instruments.push(instrument.clone());
        }
        Ok(())
    }
}

impl Inventory {
    pub fn new(mut demo: Demo) -> Self {
        // The later observations in demo.json are look-ahead test cases only.
        demo.market
            .prices
            .retain(|p| p.observed_on <= demo.valuation_on);
        demo.market
            .rates
            .retain(|r| r.observed_on <= demo.valuation_on);
        Self {
            custom: vec![],
            market: demo.market,
            snapshots: vec![Snapshot {
                portfolio: demo.portfolio,
                holdings: demo.holdings,
                manual_prices: BTreeMap::new(),
            }],
            revision: 0,
            next_account: 1,
        }
    }

    /// Open one persisted snapshot for editing. The shared revision keeps new
    /// account IDs unique even when a user edits an older snapshot.
    pub(crate) fn from_snapshot(
        snapshot: Snapshot,
        market: ObservationBook,
        revision: u32,
        custom: Vec<Instrument>,
    ) -> Self {
        Self {
            snapshots: vec![snapshot],
            custom,
            market,
            revision: revision.into(),
            next_account: revision as usize + 1,
        }
    }

    pub(crate) fn into_snapshot(mut self, index: usize) -> (Snapshot, ObservationBook) {
        (self.snapshots.remove(index), self.market)
    }

    fn value(&self, s: &Snapshot) -> Result<Valuation, String> {
        let mut market = self.market.clone();
        market.prices.extend(s.manual_prices.values().cloned());
        value_portfolio(&s.portfolio, &s.holdings, &market, s.holdings.observed_on)
            .map_err(|e| e.to_string())
    }

    pub fn view(&self, index: Option<usize>) -> Result<View, String> {
        let index = index.unwrap_or(self.snapshots.len() - 1);
        let s = self.snapshots.get(index).ok_or("Unknown snapshot")?;
        Ok(self.response(index, self.value(s)?))
    }

    fn response(&self, index: usize, valuation: Valuation) -> View {
        View {
            revision: self.revision,
            dates: self
                .snapshots
                .iter()
                .map(|s| s.holdings.observed_on)
                .collect(),
            index,
            portfolio: self.snapshots[index].portfolio.clone(),
            custom: self.custom.clone(),
            valuation,
        }
    }

    pub fn edit(&mut self, edit: Edit) -> Result<View, String> {
        if edit.revision != self.revision {
            return Err("Inventory changed. Refresh before editing again.".into());
        }
        let mut index = edit.index;
        let mut draft = self.snapshots.get(index).ok_or("Unknown snapshot")?.clone();
        let mut added = false;
        let mut new_custom = None;
        match edit.action {
            Action::Copy { date } => {
                index = self.snapshots.len();
                draft = self.snapshots[index - 1].clone();
                if date < draft.holdings.observed_on {
                    return Err("Choose the latest snapshot date or later.".into());
                }
                draft.holdings.source =
                    format!("Copied from #{} · {}", index, draft.holdings.observed_on);
                draft.holdings.observed_on = date;
            }
            Action::AddAccount { name, provider } => {
                let provider = provider.trim();
                if provider.chars().count() > 64 || provider.chars().any(char::is_control) {
                    return Err("Use up to 64 characters for the institution.".into());
                }
                let name = name.trim();
                if name.is_empty()
                    || name.chars().count() > 64
                    || name.chars().any(char::is_control)
                {
                    return Err("Enter an account name of 1–64 characters.".into());
                }
                if draft
                    .portfolio
                    .accounts
                    .iter()
                    .any(|a| a.name.eq_ignore_ascii_case(name))
                {
                    return Err("This snapshot already has that account name.".into());
                }
                draft.portfolio.accounts.push(Account {
                    id: format!("manual-{}", self.next_account),
                    name: name.into(),
                    provider: if provider.is_empty() {
                        "Independent"
                    } else {
                        provider
                    }
                    .into(),
                });
                added = true;
            }
            Action::Holding {
                account_id,
                selection,
                quantity,
                price,
                editing,
            } => {
                let creating = matches!(selection, Selection::Custom { .. });
                let item = selection.resolve(&draft, &self.custom)?;
                draft.holding(account_id, &item, quantity, price, editing)?;
                if creating {
                    new_custom = Some(item);
                }
            }
            Action::Set {
                account_id,
                ticker,
                quantity,
            } => {
                let quantity = Decimal::from_str_exact(quantity.trim())
                    .map_err(|_| "Enter a decimal quantity without commas.")?;
                let rows = &mut draft.holdings.positions;
                if let Some(p) = rows
                    .iter_mut()
                    .find(|p| p.account_id == account_id && p.ticker == ticker)
                {
                    p.quantity = quantity;
                } else {
                    rows.push(Position {
                        account_id,
                        ticker,
                        quantity,
                    });
                }
            }
            Action::Remove { account_id, ticker } => {
                let rows = &mut draft.holdings.positions;
                let i = rows
                    .iter()
                    .position(|p| p.account_id == account_id && p.ticker == ticker)
                    .ok_or("Unknown holding")?;
                rows.remove(i);
            }
        }
        if index < self.snapshots.len() && !draft.holdings.source.ends_with(" · Manual edits") {
            draft.holdings.source.push_str(" · Manual edits");
        }
        // Validate the complete candidate before publishing any changes.
        let valuation = self.value(&draft)?;
        if index == self.snapshots.len() {
            self.snapshots.push(draft);
        } else {
            self.snapshots[index] = draft;
        }
        if let Some(item) = new_custom {
            self.custom.push(item);
        }
        self.next_account += usize::from(added);
        self.revision += 1;
        Ok(self.response(index, valuation))
    }
}
