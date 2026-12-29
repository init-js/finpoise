# Financial Poise — Architecture and initial implementation plan

**Status:** Working design, revision 0.2 · 2026-12-26

This document consolidates the requirements discussed so far. It is suitable for keeping in the source repository. It intentionally contains no actual account identifiers, credentials, balances, positions, or personal financial targets. Examples are synthetic; the actual instrument registry and private loan identifiers also belong in private state, not the public repository.

## 1. Purpose

Financial Poise is a self-hostable personal investment management application. It replaces the tedious spreadsheet workflow of collecting holdings, looking up market prices and currency exchange rates, allocating assets to financial objectives, and determining what brokerage operations to perform to reach those objectives.

Repository: https://github.com/init-js/finpoise (`finpoise` is the package/workspace naming basis).

The first useful milestone is a valuation dashboard with read-only brokerage access and manual holdings entry. The planning and optimization engine is a later milestone, not a prerequisite for displaying holdings.

## 2. Design direction

The following requirements are established by our discussion:

- Rust Cargo workspace, with a small number of functionally cohesive crates. Use modules for internal decomposition.
- Reusable libraries and independently usable binaries, plus a graphical web interface.
- Explicit, mockable interfaces for external systems and interchangeable implementations; pure functions for deterministic financial computations.
- Private snapshots stored in SQLite with application-level authenticated encryption. No database server is required.
- On-demand acquisition of market and brokerage data; no unattended brokerage refresh is needed initially.
- First-class timestamped observations and reproducible valuation records; accumulate observations on refresh, without requiring historical market backfill initially.
- Every valuation input has identifiable source provenance; differing valid quotes do not require reconciliation or averaging.
- Initial brokerage integrations: Wealthsimple and Qtrade Direct Investing (qtrade.ca), not Questrade.
- Initial holdings seed consists of `(account_id, ticker, quantity)` triples.
- TypeScript is acceptable for the frontend. Stability regression tests and property-based tests using `proptest` are explicit requirements.
- CAD is the preferred reporting currency, while the original currencies of assets and observations are preserved.
- Users and portfolios are separate concepts; a user may manage multiple portfolios, and a portfolio may have multiple authorized users or represent someone without a login.
- Brokerage access begins read-only. Trade recommendations are proposed operations for human review and execution, not automatic trade submissions.

Implementation technologies, APIs and detailed security protocols below are recommendations to validate, not decisions already approved by the user.

## 3. Workspace layout

Proposed initial workspace:

```text
finpoise/
├── Cargo.toml
├── README.md
├── AGENTS.md
├── crates/
│   ├── common/       # Reusable non-financial infrastructure
│   ├── finance/      # Financial primitives and shared types
│   ├── market/       # Market and FX observations, acquisition
│   ├── brokerage/    # Brokerage and manual holding acquisition
│   ├── planner/      # Financial policies and rebalancing plans
│   └── web/          # Web server, user access and composition
├── frontend/         # Browser application (if using TypeScript)
├── fixtures/         # Synthetic data only
└── docs/
    └── architecture.md
```

| Crate | Responsibility | Outputs |
| --- | --- | --- |
| `common` | Generic persistence, serialization, encryption, secret handling, interaction contracts | Library |
| `finance` | Money, quantities, currencies, instruments, holdings, timestamps and shared valuation arithmetic | Library |
| `market` | Price and FX acquisition; ingestion of brokerage-sourced quotes, normalization, retained observations, cached reads and provenance | Library + CLI |
| `brokerage` | Brokerage and manual providers, connections, authentication challenges, accounts, holdings and optional reported prices/values; transactions later | Library + CLI |
| `planner` | Portfolio policies, earmarks, exposure, evaluation, optimization, execution plans and reconciliation | Library + CLI |
| `web` | HTTP API, authentication, authorization, portfolio selection, application orchestration and UI delivery | Binary; library if useful |

Dependency direction: `finance` and `common` are foundational; `market`, `brokerage` and `planner` consume foundations; `web` composes the applications. Avoid cycles. The planner consumes normalized holdings and market observations, not scraper implementations.

The first milestone need not implement the planner internals. Create a crate only when it has a concrete responsibility. Shared infrastructure should remain small and should not become a dumping ground for unrelated helpers.

## 4. Financial model

### Physical inventory

- A **brokerage** is a financial institution or provider.
- A **brokerage connection** is an authenticated or otherwise configured data source. One connection may expose multiple accounts; connection access is separate from portfolio access.
- An **account** is a particular financial account at an institution (e.g. registered, non-registered, cash or margin).
- An **instrument** is a financial product or currency, independent of a particular holding.
- A **position** is a quantity of an instrument held in an account. Cash balances and negative cash/margin liabilities must not be confused with positive investment assets.
- A **portfolio** is a separately managed financial state encompassing holdings, reporting currency, optional policies, pool assignments, valuations and history.

Use stable application identifiers and provider-specific identifier mappings. Tickers alone are not universally unique; exchange, currency and instrument identity must be resolved explicitly. Exact canonical identifier scheme is open.

### Instrument and account registries

An instrument registry separates identity, native currency, instrument type, valuation method, and user-defined economic classification. Internal ticker identifiers can represent cash, HISA cash, securities, mutual funds, or private receivables. Do not require a new Rust enum variant for each individual instrument; add new identifiers through data. Distinguish CAD/USD listings even where the base symbol is similar, and distinguish a Canadian-listed ETF from a US-listed instrument with the same symbol.

The initial universe includes 16 exchange-quoted instruments on Canadian and US markets (TSX, NYSE, NASDAQ as applicable), one mutual fund valued by NAV, four cash/HISA identifiers in CAD or USD, and a private loan receivable. Some US securities are not NYSE-listed even if colloquially grouped together. Actual holdings and the full registry are private.

| Instrument example | Valuation method | Economic classification |
| --- | --- | --- |
| CAD or USD cash | Face value (one in native currency) | Liquidities |
| CAD or USD HISA cash | Face value | Money Market |
| Money-market ETF | Exchange quote | Money Market |
| Equity ETF or individual stock | Exchange quote | Equities |
| Bond ETF | Exchange quote | Fixed Income |
| Mutual fund | Published NAV or dated brokerage NAV | According to fund exposure |
| Balanced ETF | Exchange quote | E.g. 60% equities / 40% fixed income |
| Crypto ETF | Exchange quote | Crypto |
| Private loan receivable | Manually recorded outstanding principal | Fixed Income |

The valuation method is independent of the allocation classification. Exposure weights describe market-value contributions, not fractions of tradable units. User-defined categories and compositions are retained for the planner; detailed policy structure remains deferred.

### Positions and manual holdings

The seed is a list of triples keyed by a stable account ID and canonical ticker ID:

```csv
account_id,ticker,quantity
demo_tfsa,DEMO_ETF,100
demo_cash,CASH_CAD,2500.00
demo_us,CASH_USD,1200.00
demo_private,DEMO_LOAN,5000.00
```

A simple account registry maps internal account IDs to provider, account name/type and portfolio membership. Import associates the triples with a dated snapshot and identifies the source; account numbers must not appear in public fixtures. Quantities may be fractional or negative where supported. Define duplicate handling and snapshot completeness during implementation; do not silently double count.

The manual holdings provider is first-class, alongside Wealthsimple and Qtrade. It must accept updated balances for accounts that cannot be acquired automatically. A private loan is represented as a receivable in a manually managed account: the user periodically supplies its outstanding principal, recorded with its observation date and manual source. Its quantity is the principal and its unit valuation is CAD 1. This reports the outstanding receivable at face value, not necessarily fair market value. No amortization schedule or loan ledger is required for milestone 1. Append a new observation rather than silently overwrite a past balance.

### Logical allocation (later)

A **pool** earmarks assets for a purpose, independent of their physical account. Typical purposes include a five-year horizon, retirement and long-term growth. A single pool can span multiple brokerages and accounts; one position can be partitioned among several pools.

An **earmark** associates a quantity of a position with a pool. Unallocated new holdings should be representable pending allocation; no earmarking operation creates or destroys units. For ordinary long holdings, assigned quantities must not exceed the underlying position. The treatment of shorts, liabilities and financing allocations requires its own rules.

The user must be able to rearrange equivalent holdings between existing pool earmarks without making physical trades, where consistent with policy. Physical account constraints and tax characteristics remain relevant.

## 5. Temporal model and valuation

Facts and observations have their own effective or observation times, independent of retrieval and evaluation times.

| Concept | Meaning |
| --- | --- |
| `observed_on` / `observed_at` | Source date or timestamp of a market observation |
| `retrieved_at` | When the application obtained that observation |
| `effective_at` | When a position change or policy revision became effective, if known |
| `recorded_at` | When the application recorded the fact |
| `valuation_at` | Cutoff/reference time for a portfolio valuation |
| `evaluated_at` | When a policy evaluation was performed |

Use date precision for daily series and timestamp precision for intraday data. Preserve the source's precision, timezone, publication/availability information when known, and provenance. Do not fabricate timestamps or imply that independently acquired snapshots were simultaneous. A policy may change independently of holdings or prices.

For each valuation input, select the latest applicable observation **at or before the valuation cutoff**. For example, a Sunday valuation uses the most recently published Bank of Canada FX observation (typically Friday, or an earlier business day on a holiday). Keep the actual publication date; do not manufacture weekend observations. For intraday or historical replay, do not use an observation known to have been published after the cutoff.

FX and prices are separate collections of observations. Retrieve the latest applicable observations on demand, cache them and accumulate history from refreshes. No historical market-price or FX backfill is required initially. If data is absent, ambiguous, or stale, show a warning and mark the valuation incomplete where appropriate. Never silently substitute zero or a future value.

### Observation provenance and selection

Every market price or NAV observation identifies its canonical instrument, native currency, value, source, observation date/time (if reported), retrieval time and price kind where known (e.g. close, last trade, NAV, brokerage-reported, manual). The corresponding FX records identify the currency pair, rate direction, source and publication/observation date. Holdings snapshots and manually entered balances also identify their source and date. Where the provider does not supply a price timestamp or kind, represent it as unknown; do not substitute the retrieval timestamp as if it were the trade time.

Prices from Wealthsimple, Qtrade or other providers may differ through timing, methodology or rounding. Exact agreement is not a requirement. Keep different observations, including corrected records, with their provenance. Select a suitable observation deterministically for each instrument and valuation, respecting the cutoff and documented source preferences; the exact precedence and tie-break rules remain to be implemented. A single selected price per canonical instrument is the recommended default for aggregating equivalent holdings across accounts. Do not average conflicting quotes or develop a complex reconciliation engine. The dashboard must identify the actual selected source and date, not merely the provider configured for refresh.

If a brokerage supplies only a total market value, do not mistake that value for a per-unit quote or silently relabel converted amounts as native prices. Any derived quote must have explicit provenance and be valid for its currency and nonzero quantity; otherwise require another quote or mark the result incomplete.

Store the exact selected observation identities or immutable values in the saved valuation. A later refresh, provider correction or change of source preferences must not alter a saved valuation's original inputs.

Recommended numeric representation: `rust_decimal` for money, unit prices, quantities, and FX rates. Decimal arithmetic avoids binary representation error for ordinary decimal amounts and simplifies reconciliation; it is not unlimited precision. Define explicit rounding and overflow/error behavior. Reserve `f64` for statistical analysis and numerical optimization where appropriate; reproducibility still requires fixed inputs, deterministic ordering and explicit rounding irrespective of numeric type. Serialize decimal financial quantities without losing precision at the TypeScript API boundary (e.g. decimal strings). The choice of library is a proposed implementation default.

A simple valuation is:

```text
native value = quantity × native unit price
reporting value = native value × FX rate (reporting currency per native currency)
portfolio value = sum of reporting values of included positions and balances
```

Avoid counting both a cash position and the same cash balance. Display net portfolio value separately from gross assets if debt or negative balances exist. Never treat brokerage buying power as owned cash.

Example (synthetic):

| Holding | Quantity | Price | FX to CAD | CAD value |
| --- | ---: | --- | ---: | ---: |
| CA-listed ETF | 100 | C$30.00 | 1 | C$3,000 |
| US-listed share | 10 | US$200.00 | 1.40 | C$2,800 |
| USD cash | 500 | US$1.00 | 1.40 | C$700 |
| CAD cash | 1,000 | C$1.00 | 1 | C$1,000 |
| **Total** | | | | **C$7,500** |

Keep the exact position snapshot, price and FX observations (or immutable references) used by each saved valuation/evaluation to make it reproducible.

Historical values require historical holdings or a reliable transaction history, not just current holdings repriced using past prices. The latter may be offered as an explicitly labeled hypothetical analysis.

### Acquisition interfaces

Separate acquiring data from consuming it. The valuation engine operates on supplied snapshots and observations without network calls.

- `MarketPriceProvider`: latest market observations for resolved instruments; historical range retrieval may be added later without forcing current consumers to change.
- `ExchangeRateProvider`: latest published rates and dated observations.
- `BrokerageProvider`: discover accounts and fetch dated holdings plus optional unit prices, NAVs, market/book values; transactions later.
- Manual and file-import implementations for holdings/balances and price observations.
- Read interfaces over retained observations or immutable market snapshots.

The existing spreadsheet workflow obtains prices directly from Wealthsimple or Qtrade. Initially prefer using their reported quotes/NAVs where accessible and suitable. Brokerage adapters normalize their observations and return them with holdings; orchestration passes the observations into the market cache/reader through shared financial types, without coupling the two provider implementations. Independent market pricing is a fallback or a later capability (e.g. instruments not yet held), not a mandatory paid dependency. Provider-neutral ports and synthetic/manual data unblock development even if actual brokerage acquisition takes time.

Wealthsimple and Qtrade are the only priority brokerage integrations. Prefer supported read-only APIs or exports and investigate authorized automated acquisition; actual capabilities, authentication, terms and export schemas need validation. Wealthsimple's holdings CSV is a promising first import path; Qtrade current-holdings export availability remains unverified. A third-party aggregator is optional, not the default.

Candidate independent sources for later assessment include Alpha Vantage, EODHD, Twelve Data, Financial Modeling Prep, and fund issuers for specific NAVs. Yahoo Finance has an unofficial integration ecosystem; assess permission and reliability before using it. No subscription or independent source has been selected, and there is no need to buy one if brokerage observations suffice.

Bank of Canada should be the preferred CAD reference FX source. Candidate integration: the public Valet API (https://www.bankofcanada.ca/valet/docs). Validate the API and supported currencies during implementation. Missing currencies may require an explicitly identified fallback source.

Reference FX rates are not executable FX quotes or necessarily the rates applicable for every tax calculation. Prefer public price APIs or downloadable data where available, and provider-specific scraping only where appropriate and authorized. Equity, ETF and mutual-fund price sources are to be selected after checking availability and terms.

## 6. Users, access and security

### User vs portfolio

A `User` is an application identity, not the financial portfolio or necessarily the legal owner of its assets. An authentication identity (e.g. passkey or an OIDC issuer/subject pair) maps to a stable internal user ID. A session represents a temporary authenticated interaction.

A portfolio membership grants authorization to a specific portfolio. Candidate roles are owner/administrator, manager and viewer; these describe application permissions, not legal ownership.

Keep authentication and authorization outside financial algorithms. Resolve access on the server for every operation and scope all repositories, jobs, and data responses appropriately. A portfolio ID received from the client is not authorization.

Brokerage connections and their credentials may span different accounts and portfolios. Keep connection permissions explicit; do not infer that a member of one portfolio may use every shared connection or see unrelated accounts. Detailed sharing and revocation can be deferred, with one authorized manager per portfolio in the first secure implementation.

### Authentication and encryption keys

Passkeys authenticate users. The server authorizes each operation and performs financial calculations in Rust. Registering or removing a passkey leaves the user's encryption keys unchanged.

Use envelope encryption with a random data key per user. Store wrapped keys in SQLite with their key IDs and master key IDs. A replaceable `KeyProvider` protects the master key outside the database, initially in a protected local file. Master key rotation rewraps user keys without rewriting snapshots. Test key recovery alongside database restoration before storing real portfolios.

### Runtime and persistence

Fail closed if the required key is unavailable. Release plaintext and key material promptly and zeroize keys where practical. The running server is trusted with decrypted data.

- Encrypt sensitive state and credentials at rest; never create plaintext temporary files.
- Keep protected application data outside the source tree; source, schemas and synthetic fixtures only belong in Git.
- Persist committed changes promptly; use schema versions, atomic replacement, file locking or a single authoritative writer, and encrypted backups.
- Separate public market data from private holdings, including keeping private tracking lists or query metadata out of public files/logs where practicable.
- Protect private responses from caching; do not log passwords, keys, account details, session tokens or holdings. Use TLS for remote access, secure session cookies and appropriate CSRF protection.
- Treat swap, core dumps, browser storage and backup handling as part of deployment security.

Possible on-disk structure (illustrative, outside source repository):

```text
financial-poise/
  config/
  identity/             # Protected non-vault authentication metadata
  market/               # Public reference data
  portfolio.sqlite3     # Encrypted snapshots and wrapped user keys
  connections/<id>/     # Separately protected brokerage credentials
  backups/              # Encrypted copies
```

### Snapshot storage

An async record store handles opaque portfolio data. A separate public market archive is planned. The prototype embeds the filtered fixture observations in each encrypted document to preserve historical values. Start with SQLite, using in-memory databases for isolated tests and temporary files for restart and migration tests.

Serialize each snapshot as one versioned JSON document with Serde. Encrypt it on the server before writing a SQLite BLOB. Keep holdings, pool earmarks and references to immutable market observations inside the document. Use revision checks for concurrent edits.

Keep the algorithm identifier explicit in the record format. The Rust enum has one supported variant.

```rust
enum EncryptionAlgorithm {
    Aes256Gcm,
}
```

Reject unsupported identifiers. Use an established AES-256-GCM library with a full 128-bit tag. Store the 96-bit nonce alongside the ciphertext and tag. Each encryption draws a fresh random nonce via OpenSSL. SQLite rejects duplicate nonces among current records under a key. The demo limits successful snapshot revisions to fewer than 2²⁴ per owner. Random nonces provide probabilistic uniqueness. Before real deployment, account for all encryption attempts across workers, retries and restored backups, and implement data-key rollover.

Authenticate the plaintext index as associated data using a stable encoding of the format version, algorithm, owner ID, snapshot ID, snapshot date, creation time, status, revision and data key ID. Index listings remain unverified until decryption. Verify the tag before using the document. A change to authenticated metadata requires fresh encryption with a new nonce.

Reserve `age` for possible portable encrypted exports.

### Interactive brokerage authentication

Provider adapters may need passwords, MFA, device approval, OAuth flows or session renewal. Separate a secret store from user interaction and external authentication. A provider can issue a typed authentication challenge; its CLI or web adapter handles the prompt and resumes or cancels the job. Never expose secrets to logs or persist them without explicit consent. The application can later support native OS keyrings as another backend, but a headless deployment need not depend on a desktop keyring.

## 7. Planner backlog (not part of initial dashboard)

The following capabilities must remain possible without committing to the detailed policy schema or optimizer now:

- A hierarchical allocation policy with proportions relative to parents, absolute quantities, absolute monetary amounts, remainder allocations, and potentially ranges.
- User-defined categories (e.g. equity, fixed income, money markets), reusable instrument groups and alternative/substitutable instruments.
- Analytical composition: a balanced ETF can contribute, for example, 60% of its market value to equity and 40% to fixed income while remaining one tradable instrument.
- Differentiate actual nested pools (if required) from analytical allocation objectives. It remains open whether purpose pools themselves need nesting or only their policy trees do.
- Pool funding objectives between pools, and allocation objectives within pools; the precise funding policy remains open.
- Fuzzy targets, tolerance, priorities and conflicting-objective reporting.
- Minimize unnecessary selling, transaction volume and costs, including realized gains and account-specific preferences. Prefer account types according to policy, not hardcoded assumptions.
- Plan logical allocation/reallocation, buys/sells, transfers and currency conversions where feasible; account for fees, availability, tax implications and restrictions.
- Produce a persistent, explainable ordered execution plan and its projected valuation, validate intermediate states, and distinguish planned from actual executed operations. Support manual confirmation and reconciliation.
- Track actual historical observations and plan revisions. Determine appropriate historical import/transaction reconciliation and tax models later.

Example policy requirement: a growth pool targets 20% fixed income, 80% equity; within equity, hold 50 units of a specified instrument and allocate the remainder to one or more accepted equity ETFs. The conflict and remainder semantics, exposure overlap, and human-editable policy representation remain open. YAML or TOML are candidates, not commitments.

## 8. Testability

Use traits for replaceable behaviors and system boundaries, not for every data type. Concrete domain types and pure functions should implement actual calculations.

Potential ports include price/FX providers, brokerage providers, state stores, secret stores, user interaction, and clock where necessary. Pass evaluation time explicitly to computation. The binaries are composition roots.

- Unit tests: decimal valuation, FX direction, latest-applicable lookup, manual face-value balances, rounding and missing data.
- **Stability/regression tests:** commit immutable synthetic position/price/FX snapshots plus expected valuation outputs; replay across code revisions and flag changes. Keep provider responses and selected observation provenance fixed; neither wall-clock time nor a network refresh may affect these results. Changes to expected outputs require deliberate review.
- Provider contract tests: normalized IDs, complete snapshots, observation dates, error semantics and authentication challenge handling.
- Persistence tests: encrypted round trip, incorrect secret, invalid file, atomic write and schema version.
- **Property-based tests (Rust `proptest`):** generate valid and edge-case portfolios; test conservation of quantities, permutation and position-splitting invariance (before presentation rounding), reconciliation of account totals, FX direction, no future observations, deterministic quote selection, serialization round trips, and explicit handling of missing data. Persist minimized failing regression cases in Git. Use deterministic fixtures/seeds where needed and bound generated arithmetic to valid ranges or assert explicit overflow errors.
- Authorization tests: cross-user and cross-portfolio denial; locked state, expiry, scope and credential isolation.
- Integration tests: synthetic fixtures from import through API and rendered dashboard.
- Later: planner invariant tests and sanitized spreadsheet-derived test cases.

Network integrations are not required for routine tests; use fake providers and deterministic fixtures. Keep live-provider tests separate and opt-in. Never commit real financial data or credentials.

Recommended stability fixture structure:

```text
fixtures/valuation/
  basic/
    positions.json
    prices.json
    exchange_rates.json
    expected.json
  multi_currency/
  fractional_shares/
  negative_cash/
  manual_receivable/
  conflicting_sources/
  missing_prices/
  weekend_valuation/
```

A saved valuation must be reproducible after new quotes arrive or sources disagree, using the original observation set and relevant policy/algorithm revision. A regression suite checks software changes; versioned valuation records preserve the historical inputs and outputs.

## 9. Milestone 1 — Holdings and valuation dashboard

**Goal:** see what an investment portfolio is worth in Canadian dollars without manually checking each instrument.

Recommended scope:

1. Define foundational currency, money, instrument, position, account, portfolio and observation types, plus the two registries and source provenance.
2. Create synthetic fixtures and stability tests; implement valuation against mock holdings, prices and FX, including manual cash/HISA and loan balances.
3. Add manual entry and seed import for `(account_id, ticker, quantity)` triples. Stable account and instrument IDs survive subsequent snapshots.
4. Implement market acquisition ports, an in-memory observation cache and Bank of Canada latest applicable FX adapter. Support manually entered and brokerage-reported price/NAV observations; no historical backfill or paid price subscription needed.
5. Provide a web API and dashboard:
   - Portfolio selector and total value in CAD, with gross/net distinction as necessary.
   - Breakdown by brokerage/manual account, account, instrument and native currency.
   - Holdings table with quantity, currency, price, actual price source/date, FX source/rate/date, holdings source/date and CAD equivalent.
   - On-demand refresh, status and errors; do not discard good cached values just because a refresh fails.
   - Manual balance entry and price observation entry where needed.
   - Allocation charts based on actual current values (not policy targets yet).
   - Local fixture demonstration without personal data.
6. Add authenticated user/portfolio access and encrypted persistent state before importing real financial data or exposing the service remotely.
7. Prioritize Wealthsimple and Qtrade read-only holdings imports, including reported prices/NAVs where available, then authorized on-demand automated acquisition. Independent quote adapters are optional fallback implementations after coverage testing.

The fixture-only dashboard can be developed without implementing authentication and encrypted storage first, provided it binds to localhost and contains only synthetic data. Real financial usage requires the security boundary above. Real brokerage credentials are not needed for the initial fixture/import milestone. Authenticated live acquisition is a follow-up within the inventory/valuation work, dependent on verified provider access.

### Proposed technical defaults

| Area | Recommendation | Status |
| --- | --- | --- |
| Rust server | Axum + Tokio | Proposed |
| Frontend | Svelte + TypeScript + Vite, compiled assets served by Axum; ECharts candidate | TypeScript accepted; framework proposed |
| Application hosting | Local development, then self-hosted on Linux (e.g. stoic), private HTTPS/Tailscale access | Proposed |
| Storage | SQLite with AES-256-GCM snapshot BLOBs and a separate public market cache | Synthetic snapshots implemented |
| Financial primitives | rust_decimal for financial arithmetic; f64 for suitable numerical algorithms; explicit currency and timestamps | Proposed implementation |
| Base reporting currency | CAD, configurable per portfolio | CAD agreed; configurability proposed |
| First data input | Dated triples (account_id, ticker, quantity), manual balances and synthetic fixtures | Agreed shape; wire format proposed |
| FX | Bank of Canada, latest applicable published observation | Agreed |
| Prices | Brokerage-reported prices/NAVs first; explicit source and timestamp; manual/fake provider | Source provenance agreed; independent providers deferred |
| Brokerage priorities | Wealthsimple and Qtrade Direct Investing | Agreed |
| Historical market backfill | Defer; preserve observations made through refresh | Agreed |
| Authentication | WebAuthn passkeys and server-managed sessions | Implemented |

A small REST-style API might include portfolio listing, holdings, valuations and refresh actions. Exact paths and wire schemas should be established alongside working code. All financial calculations remain in Rust; the frontend displays results.

### Acceptance criteria

- A fresh development checkout can show a synthetic portfolio without live credentials or a database.
- The above example totals C$7,500 exactly before any display rounding.
- The same position snapshots, price and FX observations reproduce the same valuation; stability fixtures and proptest suite run offline.
- The dashboard exposes the actual source and date of each price/NAV, FX rate and holdings snapshot. When providers disagree, a valid selected source is traceable; no averaging or retroactive change to saved valuations.
- A manually entered loan principal and HISA/cash balances value at face value, with FX where applicable. Updating them records a dated observation without rewriting history.
- A weekend lookup selects the last applicable source observation without changing its source date.
- Missing price/FX data is visible and does not manufacture a complete total.
- Account breakdowns reconcile to the total with no cash double-counting.
- A refresh updates data and reports partial failures; deterministic tests do not make network calls.
- Before real-data use, private data persists encrypted outside the repository and portfolio access is scoped to authorized users.

## 10. Decisions to make next

No major domain design decision blocks a fixture-only end-to-end valuation screen. The recommended next step is implementation with mock providers, not further planner design.

Open choices before or during implementation:

1. **Frontend stack:** TypeScript is accepted; Svelte + Vite and ECharts are proposed defaults with Axum/Tokio. React is also possible; no separate production Node.js server is required.
2. **Initial data:** obtain a sanitized spreadsheet or seed CSV with triples and the account/ticker registry structure. Preserve representative fractional quantities, balances and categories. The full real spreadsheet must remain outside Git.
3. **Brokerage acquisition:** verify the exact formats and available read-only access for Wealthsimple and Qtrade; initially prefer exports, then automate on demand where permitted. Independent market-provider selection can wait; choose and verify fallback providers only when needed.
4. **Deployment/security:** local synthetic prototype first. Before importing real data or remote access, review session security, key management and encrypted persistence. Decide whether deployment is on the user's self-hosted Linux machine or elsewhere; no public exposure by default.
5. **Quote selection:** implement deterministic tie-break behavior, unknown/stale observations and source preferences, making provenance visible. No requirement for prices from multiple sources to agree.
6. **Numeric representation:** establish Decimal precision, wire encoding and rounding conventions; f64 for appropriate non-accounting algorithms remains a proposed default.

The repository is identified: https://github.com/init-js/finpoise. No repository changes have been made as part of this document update.

The policy format, optimizer, advanced role management, automatic login, passkey PRF integration, amortization schedules, and historical backfill can wait.
