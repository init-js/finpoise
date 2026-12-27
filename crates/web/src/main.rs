use axum::{extract::State, http::StatusCode, routing::get, Json, Router};
use finpoise_brokerage::{FixtureProvider, HoldingsProvider};
use finpoise_finance::{value_portfolio, Valuation};
use finpoise_web::{demo, Demo};
use tower_http::services::ServeDir;

async fn valuation(State(data): State<Demo>) -> Result<Json<Valuation>, (StatusCode, String)> {
    let snapshot = FixtureProvider(data.holdings)
        .snapshot()
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    value_portfolio(&data.portfolio, &snapshot, &data.market, data.valuation_on)
        .map(Json)
        .map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e.to_string()))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let app = Router::new()
        .route("/api/valuation", get(valuation))
        .with_state(demo()?)
        .fallback_service(ServeDir::new("frontend/dist"));
    // Fixture-only prototype. No authentication: intentionally loopback only.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:3000").await?;
    println!("Finpoise synthetic demo: http://127.0.0.1:3000");
    axum::serve(listener, app).await?;
    Ok(())
}
