use super::{Error, Feed, Listing, Result};
use serde::Deserialize;
use std::collections::HashSet;

/// The caller chooses a directory, never a URL or a credential. Test transports
/// return the same response bytes and HTTP statuses as the real transport.
pub trait HttpTransport {
    fn get(&self, feed: Feed) -> Result<(u16, Vec<u8>)>;
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Security {
    code: String,
    name: String,
    country: String,
    exchange: String,
    currency: String,
    #[serde(rename = "Type")]
    security_type: String,
    isin: Option<String>,
}

// Preserve the original provider code as well as the display symbol. Hyphens
// on US tickers can mean several things, so don't rewrite them generically.
fn symbol(feed: Feed, code: &str, security_type: &str) -> String {
    if feed == Feed::Us {
        return code.into();
    }
    if security_type == "Preferred Stock" {
        if let Some((base, class)) = code.rsplit_once("-P") {
            if !class.is_empty() && !class.starts_with("R-") {
                return format!("{base}.PR.{class}");
            }
        }
    }
    code.replace('-', ".")
}

pub(super) fn parse(feed: Feed, bytes: &[u8]) -> Result<Vec<Listing>> {
    let rows: Vec<Security> = serde_json::from_slice(bytes)
        .map_err(|e| Error::Json(feed.code(), e.line(), e.column()))?;
    let mut seen = HashSet::new();
    let mut listings = Vec::new();
    for (i, row) in rows.into_iter().enumerate() {
        let invalid = |reason| Error::Invalid(feed.code(), i + 1, reason);
        let venue = match feed {
            Feed::Toronto if row.exchange == "TO" => "TSX",
            Feed::Venture if row.exchange == "V" => "TSXV",
            Feed::Us => match row.exchange.as_str() {
                "NYSE" => "NYSE",
                "NASDAQ" => "NASDAQ",
                "NYSE ARCA" => "NYSE ARCA",
                "" => return Err(invalid("missing exchange")),
                _ => continue, // The US composite also includes OTC, funds and other venues.
            },
            _ => return Err(invalid("wrong exchange")),
        };
        // Provider names sometimes contain tabs or line breaks. Keep the original
        // bytes in the cache and normalize whitespace only for display/search.
        let name = row.name.split_whitespace().collect::<Vec<_>>().join(" ");
        for (field, value) in [
            ("Code", &row.code),
            ("Currency", &row.currency),
            ("Name", &name),
            ("Type", &row.security_type),
            ("Country", &row.country),
        ] {
            if value.trim().is_empty() || value.chars().any(char::is_control) {
                return Err(invalid(field));
            }
        }
        if !matches!(row.currency.as_str(), "CAD" | "USD") {
            return Err(invalid("unsupported currency"));
        }
        let code = row.code.trim().to_ascii_uppercase();
        let security_type = row.security_type.trim();
        let display = symbol(feed, &code, security_type);
        if !seen.insert((venue, code.clone())) {
            return Err(invalid("duplicate exchange and code"));
        }
        listings.push(Listing {
            symbol: display,
            alias: format!("{code}.{}", feed.code()),
            exchange: venue.into(),
            currency: row.currency,
            name,
            security_type: security_type.into(),
            isin: row.isin.filter(|id| !id.trim().is_empty()),
        });
    }
    Ok(listings)
}
