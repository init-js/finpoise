use chrono::{DateTime, SecondsFormat, Utc};
use clap::{Args, Parser, Subcommand};
use finpoise_market::catalogue::{Catalogue, Error, Feed, HttpTransport, MAX_BYTES};
use serde::Deserialize;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

#[derive(Parser)]
#[command(version, about = "Finpoise catalogue maintenance")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Manage the shared local market catalogue.
    Symbols {
        #[command(subcommand)]
        action: Symbols,
    },
}

#[derive(Subcommand)]
enum Symbols {
    /// Reconcile listings from the local gzip cache. Offline unless --re-fetch is given.
    Rebuild {
        /// Replace cached responses from EODHD. One request per selected feed.
        #[arg(long)]
        re_fetch: bool,
        /// Directory to rebuild. US covers NYSE, Nasdaq and NYSE Arca together.
        #[arg(long,value_parser=["TSX","TSXV","US"],ignore_case=true)]
        exchange: Option<String>,
    },
    /// Search by symbol, provider alias, ISIN or name.
    Search(Search),
    /// Report last fetch and rebuild times (UTC) and listing counts.
    Status,
}

#[derive(Args)]
struct Search {
    query: String,
    #[arg(long,value_parser=["TSX","TSXV","NYSE","NASDAQ","NYSE ARCA"],ignore_case=true)]
    exchange: Option<String>,
    #[arg(long,value_parser=["CAD","USD"],ignore_case=true)]
    currency: Option<String>,
    #[arg(long,default_value_t=20,value_parser=clap::value_parser!(u16).range(1..=500))]
    limit: u16,
}

#[derive(Deserialize)]
struct Secrets {
    eodhd: Credentials,
}

#[derive(Deserialize)]
struct Credentials {
    api_key: String,
}

struct Eodhd {
    http: ureq::Agent,
    credentials: Credentials,
}

impl Eodhd {
    fn from_file(path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if path.metadata()?.permissions().mode() & 0o077 != 0 {
                return Err("Restrict secrets.toml to its owner (chmod 600).".into());
            }
        }
        let contents = fs::read_to_string(path)?;
        // TOML diagnostics and HTTP errors may include the secret. Never print them.
        let config: Secrets =
            toml::from_str(&contents).map_err(|_| "Expected [eodhd] api_key in secrets.toml")?;
        if config.eodhd.api_key.trim().is_empty() {
            return Err("Empty EODHD key".into());
        }
        let http = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .max_idle_connections(0)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(45)))
            .build()
            .into();
        Ok(Self {
            http,
            credentials: config.eodhd,
        })
    }
}

impl HttpTransport for Eodhd {
    fn get(&self, feed: Feed) -> finpoise_market::catalogue::Result<(u16, Vec<u8>)> {
        let code = feed.code();
        eprintln!("Requesting EODHD {code}…");
        let mut response = self
            .http
            .get(format!("https://eodhd.com/api/exchange-symbol-list/{code}"))
            .query("api_token", &self.credentials.api_key)
            .query("fmt", "json")
            .call()
            .map_err(|_| Error::Network(code))?;
        let status = response.status().as_u16();
        if status != 200 {
            return Ok((status, vec![]));
        }
        let bytes = response
            .body_mut()
            .with_config()
            .limit(MAX_BYTES)
            .read_to_vec()
            .map_err(|_| Error::Network(code))?;
        Ok((status, bytes))
    }
}

fn directory(variable: &str, default: &str) -> Result<PathBuf, &'static str> {
    let path = match env::var_os(variable).filter(|v| !v.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(env::var_os("HOME").ok_or("HOME is required")?).join(default),
    };
    if !path.is_absolute() {
        return Err("Catalogue paths must be absolute");
    }
    Ok(path.join("finpoise"))
}

fn timestamp(value: &str) -> Result<String, chrono::ParseError> {
    Ok(DateTime::parse_from_rfc3339(value)?
        .with_timezone(&Utc)
        .to_rfc3339_opts(SecondsFormat::Secs, true))
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let Command::Symbols { action } = Cli::parse().command;
    let state = directory("XDG_STATE_HOME", ".local/state")?;
    let path = state.join("market.sqlite3");
    let catalogue = match action {
        Symbols::Rebuild { re_fetch, exchange } => {
            let cache = directory("XDG_CACHE_HOME", ".cache")?.join("eodhd");
            let feeds: &[Feed] = match exchange.map(|value| value.to_ascii_uppercase()).as_deref() {
                Some("TSX") => &[Feed::Toronto],
                Some("TSXV") => &[Feed::Venture],
                Some("US") => &[Feed::Us],
                None => &Feed::ALL,
                _ => return Err("Unknown exchange".into()),
            };
            let live = if re_fetch {
                Some(Eodhd::from_file(
                    &directory("XDG_CONFIG_HOME", ".config")?.join("secrets.toml"),
                )?)
            } else {
                None
            };
            fs::create_dir_all(&state)?;
            fs::create_dir_all(&cache)?;
            let mut db = Catalogue::writer(&path, &cache.join("responses.sqlite3"))?;
            db.rebuild(
                feeds,
                live.as_ref().map(|h| h as &dyn HttpTransport),
                Utc::now(),
            )?;
            println!(
                "Rebuilt {} from {}.",
                if feeds.len() == 1 {
                    feeds[0].code()
                } else {
                    "all directories"
                },
                if re_fetch { "EODHD" } else { "local cache" }
            );
            db
        }
        Symbols::Status | Symbols::Search(_) if !path.exists() => {
            return Err(
                "Catalogue missing. Run symbols rebuild (add --re-fetch for the first download)."
                    .into(),
            )
        }
        Symbols::Status => Catalogue::read(&path)?,
        Symbols::Search(search) => {
            if search.query.trim().is_empty() {
                return Err("Provide a non-empty query.".into());
            }
            let db = Catalogue::read(&path)?;
            let matches = db.search(
                &search.query,
                search.exchange.as_deref(),
                search.currency.as_deref(),
                search.limit,
            )?;
            if matches.is_empty() {
                println!("No matching active listings.");
                return Ok(());
            }
            println!(
                "{:<14} {:<10} {:<9} {:<17} {:<16} NAME",
                "SYMBOL", "EXCHANGE", "CURRENCY", "SECURITY TYPE", "EODHD"
            );
            for l in matches {
                println!(
                    "{:<14} {:<10} {:<9} {:<17} {:<16} {}",
                    l.symbol, l.exchange, l.currency, l.security_type, l.alias, l.name
                );
            }
            return Ok(());
        }
    };
    let statuses = catalogue.status()?;
    if statuses.is_empty() {
        println!("Empty catalogue.");
        return Ok(());
    }
    println!(
        "{:<11} {:>7} {:>9}  {:<20} REBUILT",
        "EXCHANGE", "ACTIVE", "INACTIVE", "FETCHED"
    );
    let total: usize = statuses.iter().map(|s| s.active).sum();
    for s in statuses {
        println!(
            "{:<11} {:>7} {:>9}  {:<20} {}",
            s.exchange,
            s.active,
            s.inactive,
            timestamp(&s.fetched)?,
            timestamp(&s.rebuilt)?
        );
    }
    println!("{total} active listings");
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
