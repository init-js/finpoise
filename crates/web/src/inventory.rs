//! Synthetic, fixture-based inventory. Snapshot indices are stable and append-only.
use crate::Demo;
use chrono::NaiveDate;
use finpoise_finance::{
    value_portfolio, Account, HoldingsSnapshot, Portfolio, Position, Valuation,
};
use finpoise_market::ObservationBook;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Snapshot {
    portfolio: Portfolio,
    holdings: HoldingsSnapshot,
}

pub struct Inventory {
    snapshots: Vec<Snapshot>,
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
            market: demo.market,
            snapshots: vec![Snapshot {
                portfolio: demo.portfolio,
                holdings: demo.holdings,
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
    ) -> Self {
        Self {
            snapshots: vec![snapshot],
            market,
            revision: revision.into(),
            next_account: revision as usize + 1,
        }
    }

    pub(crate) fn into_snapshot(mut self, index: usize) -> (Snapshot, ObservationBook) {
        (self.snapshots.remove(index), self.market)
    }

    fn value(&self, s: &Snapshot) -> Result<Valuation, String> {
        value_portfolio(
            &s.portfolio,
            &s.holdings,
            &self.market,
            s.holdings.observed_on,
        )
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
        self.next_account += usize::from(added);
        self.revision += 1;
        Ok(self.response(index, valuation))
    }
}
