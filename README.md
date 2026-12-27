# Finpoise — synthetic first slice

**Status: source scaffold, not yet compiled.** No real financial data, brokerage credentials, or live market connections are involved. The GitHub repository was not accessible from the authoring environment; this archive is a standalone starter.

The workspace contains four crates: finance (pure valuation), market (observation lookup), brokerage (replaceable holdings provider), web (Axum composition root and API). The planner and general infrastructure crates are deferred until needed.

## Run locally

Install stable Rust/Cargo and a recent supported Node.js version. From repository root:

```sh
cargo test --workspace
cd frontend
npm install
npm run check
npm run build
cd ..
cargo run -p finpoise-web
```

Open http://127.0.0.1:3000. For frontend development, run the Rust server in one terminal and `cd frontend && npm run dev` in another. Vite proxies API calls to Rust. This prototype serves built UI assets from `frontend/dist`, not embedded in the binary yet.

## First synthetic case

The fixed Sunday valuation uses Friday quotes and synthetic FX. It totals CAD 10,000: CAD ETF 3,000, USD stock 2,800, CAD cash 1,000, USD cash 700 and a private receivable 2,500. Later observations must be excluded. The refresh button reloads the fixed fixture, not external data. Financial values are sent as decimal strings; browser conversion to Number is only for display/charting. No actual transactions occur.

Tests cover a fixed valuation, missing quotes, source ordering and generated conservation/permutation invariants. The crate boundary and price selection tie-breaker (date, source, ID, value) are provisional. Initial date precision is daily, with no source retrieval timestamp yet. No auth, persistence, live data, file import, or editing is implemented. Never use this prototype for actual financial data.

## Next
- Compile, format, run tests/checks, resolve dependencies and commit Cargo.lock/package-lock.json.
- Add account and position import, provenance including retrieval times, price kinds, stable IDs, FX adapter, and authenticated encrypted storage.
- Validate brokerage data acquisition. Do not implement automated scraping before verifying access.
