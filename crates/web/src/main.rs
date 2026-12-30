mod auth;

use axum::{
    extract::{Query, State},
    http::StatusCode,
    routing::get,
    Extension, Json, Router,
};
use finpoise_brokerage::{FixtureProvider, HoldingsProvider};
use finpoise_finance::Instrument;
use finpoise_market::catalogue::Catalogue;
use finpoise_web::{
    demo,
    inventory::{listed, Action, Edit, Selection as InstrumentSelection, View},
    storage::{Error, Store},
};
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::Arc;
use tower_http::services::{ServeDir, ServeFile};

use uuid::Uuid;

type Shared = Arc<Store>;

fn storage_error(error: Error) -> (StatusCode, String) {
    let status = match error {
        Error::Missing => StatusCode::NOT_FOUND,
        Error::Conflict => StatusCode::CONFLICT,
        Error::Edit(_) => StatusCode::UNPROCESSABLE_ENTITY,
        _ => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Inventory unavailable.".into(),
            )
        }
    };
    (status, error.to_string())
}

type Response = Result<Json<View>, (StatusCode, String)>;

#[derive(Deserialize)]
struct Selection {
    index: Option<usize>,
}

async fn valuation(
    State(data): State<Shared>,
    Extension(id): Extension<Uuid>,
    Query(q): Query<Selection>,
) -> Response {
    data.view(id, q.index)
        .await
        .map(Json)
        .map_err(storage_error)
}

#[derive(Clone)]
struct MarketPath(PathBuf);

#[derive(Deserialize)]
struct Search {
    query: String,
}

type ApiError = (StatusCode, String);

impl MarketPath {
    async fn read<T: Send + 'static>(
        &self,
        operation: impl FnOnce(Catalogue) -> finpoise_market::catalogue::Result<T> + Send + 'static,
    ) -> Result<T, ApiError> {
        let path = self.0.clone();
        let unavailable = || {
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "Local catalogue unavailable".into(),
            )
        };
        tokio::task::spawn_blocking(move || operation(Catalogue::read(&path)?))
            .await
            .map_err(|_| unavailable())?
            .map_err(|_| unavailable())
    }
}

fn invalid_listing() -> ApiError {
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        "Listing unavailable. Search again.".into(),
    )
}

async fn instruments(
    Extension(path): Extension<MarketPath>,
    Json(Search { query }): Json<Search>,
) -> Result<Json<Vec<Instrument>>, ApiError> {
    if query.trim().is_empty() || query.len() > 256 {
        return Err((StatusCode::BAD_REQUEST, "Invalid instrument search".into()));
    }
    let rows = path
        .read(move |db| db.search(&query, None, None, 24))
        .await?;
    let items = rows
        .into_iter()
        .map(listed)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| invalid_listing())?;
    Ok(Json(items))
}

async fn edit(
    State(data): State<Shared>,
    Extension(id): Extension<Uuid>,
    Extension(path): Extension<MarketPath>,
    Json(mut change): Json<Edit>,
) -> Response {
    if let Action::Holding { selection, .. } = &mut change.action {
        if let InstrumentSelection::Catalogue { exchange, alias } = selection {
            let (exchange, alias) = (exchange.clone(), alias.clone());
            let listing = path
                .read(move |db| db.active_listing(&exchange, &alias))
                .await?
                .ok_or_else(invalid_listing)?;
            let item = listed(listing).map_err(|_| invalid_listing())?;
            *selection = InstrumentSelection::Resolved(item);
        }
    }
    data.edit(id, change).await.map(Json).map_err(storage_error)
}

fn expiry_settings() -> Result<(auth::ExpiryPolicy, std::time::Duration), Box<dyn std::error::Error>>
{
    let mut policy = auth::ExpiryPolicy::default();
    let mut cleanup = std::time::Duration::from_secs(300);
    for (name, ttl) in [
        ("FINPOISE_CLEANUP_SECONDS", &mut cleanup),
        ("FINPOISE_SESSION_SECONDS", &mut policy.session),
        ("FINPOISE_CEREMONY_SECONDS", &mut policy.ceremony),
        ("FINPOISE_CONFIRMATION_SECONDS", &mut policy.confirmation),
    ] {
        if let Some(value) = std::env::var_os(name) {
            let seconds = value
                .to_string_lossy()
                .parse()
                .map_err(|_| format!("{name} must be a positive integer"))?;
            *ttl = std::time::Duration::from_secs(seconds);
        }
    }
    if cleanup.is_zero() {
        return Err("FINPOISE_CLEANUP_SECONDS must be positive".into());
    }
    Ok((policy, cleanup))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut seed = demo()?;
    seed.holdings = FixtureProvider(seed.holdings).snapshot()?;
    let port = std::env::var("FINPOISE_PORT")
        .unwrap_or_else(|_| "3000".into())
        .parse::<u16>()?;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    let port = listener.local_addr()?.port();
    let dir = std::path::PathBuf::from(std::env::var("HOME")?).join(".local/state/finpoise");
    let origin_port = std::env::var("FINPOISE_UI_PORT")
        .ok()
        .map(|v| v.parse::<u16>())
        .transpose()?
        .unwrap_or(port);
    let profiles = std::env::var_os("FINPOISE_PROFILE_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| dir.clone());
    let store = auth::FileUserStore::open(profiles.clone()).await?;
    let (expiry, cleanup_period) = expiry_settings()?;
    let config = auth::AuthConfig {
        expiry,
        state: auth::ExpiryStore::open(profiles.join("auth.sqlite3")).await?,
        outbox: Arc::new(auth::DemoOutbox(dir.join("outbox"))),
        rp_id: "localhost".into(),
        rp_name: "Finpoise".into(),
        origin: format!("http://localhost:{origin_port}").parse()?,
    };
    let auth = auth::Auth::open(config, store).await?;
    let (browser, sessions) = auth.lock().await.sessions();
    let key_path = std::env::var_os("FINPOISE_MASTER_KEY_FILE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| profiles.join("portfolio.key"));
    let inventory = Store::open(profiles, key_path, seed).await?;
    // Serve the app shell only for known browser routes. Unknown API and asset
    // requests must still return 404.
    let market = std::env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map(|p| PathBuf::from(p).join("finpoise"))
        .unwrap_or(dir)
        .join("market.sqlite3");
    let mut app = Router::new()
        .route("/api/instruments", axum::routing::post(instruments))
        .route("/api/valuation", get(valuation).post(edit))
        .layer(Extension(MarketPath(market)))
        .with_state(Arc::new(inventory))
        .route_layer(axum::middleware::from_fn_with_state(
            (browser, sessions.clone()),
            auth::require,
        ))
        .merge(
            Router::new()
                .route("/api/auth", axum::routing::post(auth::handle))
                .with_state(auth),
        );
    for path in [
        "/login",
        "/register",
        "/inventory",
        "/profile",
        "/profile/security",
        "/snapshots/{number}",
        "/snapshots/{number}/inventory",
    ] {
        app = app.route_service(path, ServeFile::new("frontend/dist/index.html"));
    }
    let app =
        app.fallback_service(ServeDir::new("frontend/dist"))
            .layer(axum::middleware::map_response(
                |mut response: axum::response::Response| async move {
                    let headers = response.headers_mut();
                    headers.insert(
                        "cache-control",
                        axum::http::HeaderValue::from_static("no-store"),
                    );
                    headers.insert(
                        "content-security-policy",
                        axum::http::HeaderValue::from_static(
                            "frame-ancestors 'none'; base-uri 'none'; form-action 'self'",
                        ),
                    );
                    response
                },
            ));
    println!("Finpoise synthetic demo: http://localhost:{port}");
    let cleanup = tokio::spawn(sessions.cleanup_loop(cleanup_period));
    let result = axum::serve(listener, app).await;
    cleanup.abort();
    result?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn inventory_edits_are_scoped_to_the_authenticated_user() {
        let data = Arc::new(Store::memory(demo().unwrap()).unwrap());
        let first = Uuid::from_u128(1);
        let second = Uuid::from_u128(2);
        let change = serde_json::from_value(serde_json::json!({
            "index":0,"revision":0,"action":"add_account","name":"Synthetic savings"
        }))
        .unwrap();
        let _ = edit(
            State(data.clone()),
            Extension(first),
            Extension(MarketPath(PathBuf::new())),
            Json(change),
        )
        .await
        .unwrap();
        for (id, expected) in [(second, 0), (first, 1)] {
            let Json(view) = valuation(
                State(data.clone()),
                Extension(id),
                Query(Selection { index: None }),
            )
            .await
            .unwrap();
            assert_eq!(view.revision, expected);
            assert_eq!(
                view.portfolio
                    .accounts
                    .iter()
                    .any(|a| a.name == "Synthetic savings"),
                id == first
            );
        }
    }
}
