//! Read-only holdings acquisition port; no real credentials or broker connections yet.
use finpoise_finance::HoldingsSnapshot;

#[derive(Debug, thiserror::Error)]
pub enum HoldingsError {
    #[error("holdings unavailable: {0}")]
    Unavailable(String),
}

pub trait HoldingsProvider {
    fn snapshot(&self) -> Result<HoldingsSnapshot, HoldingsError>;
}

#[derive(Clone)]
pub struct FixtureProvider(pub HoldingsSnapshot);

impl HoldingsProvider for FixtureProvider {
    fn snapshot(&self) -> Result<HoldingsSnapshot, HoldingsError> {
        Ok(self.0.clone())
    }
}
