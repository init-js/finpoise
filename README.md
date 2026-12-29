# Finpoise — synthetic first slice

**Status: localhost-only synthetic dashboard.** No real financial data, brokerage credentials or live market connections are involved.

The workspace contains four crates: finance (pure valuation), market (observation lookup), brokerage (replaceable holdings provider), web (Axum composition root and API). The planner and general infrastructure crates are deferred until needed.

See the [roadmap](ROADMAP.md) for upcoming work, open decisions and completed features.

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

Open http://localhost:3000 in a current browser with WebAuthn JSON support. For frontend development, run `FINPOISE_UI_PORT=5173 cargo run -p finpoise-web` and `cd frontend && npm run dev` in separate terminals. Open http://localhost:5173. Vite proxies API calls to Rust. This prototype serves built UI assets from `frontend/dist`, not embedded in the binary yet.

## Formatting

From the repository root, run `make format` to apply rustfmt across the Rust workspace and Prettier across the frontend, including TypeScript and Svelte. The Rust spacing tool adds blank lines between definitions and methods while keeping imports grouped. Run `make format-check` to check formatting without writing source files. Plain `cargo fmt` and rust-analyzer format-on-save use rustfmt alone.

The frontend build also formats source files before Vite runs. A TypeScript spacing pass separates top-level declarations with blank lines while keeping consecutive imports and variable declarations together. It covers Svelte scripts too.

These commands require Make, Cargo with rustfmt, Node.js and npm. Run `npm ci --prefix frontend` once to install the pinned frontend tools. In VS Code, install the recommended workspace extensions for automatic formatting on save.

## Browser regression tests

With stable Cargo and a current Node.js LTS on your PATH, run from the repository root:

```bash
cd frontend
npm ci
npx playwright install chromium --only-shell
npm run test:e2e
```

After setup, repeat just `npm run test:e2e` from `frontend`. The Playwright suite builds the Rust binary and UI, starts two loopback servers on OS-assigned ports, and shares a disposable profile directory between them. It reads synthetic confirmations from a private test outbox and uses Chromium virtual WebAuthn authenticators. No running app, real passkey or mail service is required. Teardown stops the test servers and removes the temporary directory.

The tests cover anonymous access denial, registration, secondary addresses, backup passkeys, sign-in and logout across workers, and inventory isolation. Authentication requests alternate between workers while inventory requests stay on the primary. Native Windows Hello dialogs and physical devices are outside this suite.

## Local passkeys

Choose **Sign in with a passkey** to let the browser show discoverable credentials. Sign-in requires no email. The server checks the selected credential against its saved user ID and verifies the signed challenge before issuing a session. Each user has an independent UUID and inventory.

Choose **Create an account** and enter a synthetic address such as `alex@example.test`. Any domain is accepted. Addresses are stored locally in plain text, so synthetic addresses are recommended. Run the displayed command on the server to read the demo code from `~/.local/state/finpoise/outbox/<request>.txt`. The UUID in the filename identifies the request. Enter the six digits on the last line, then create a discoverable passkey. Registration codes expire after ten minutes by default, allow five attempts, and can be replaced after 30 seconds. A replacement invalidates the previous request. Creating a user requires successful passkey registration. Additional email addresses under **Profile → Security** still use a signed token with one attempt. This simulation sends no mail and leaves addresses marked unverified. Never use a demo code or email match for recovery or federated account linking.

User IDs, demo addresses and public credential records persist in unencrypted `~/.local/state/finpoise/users.json`. Set `FINPOISE_PROFILE_DIR` to isolate the user file and lock for a separate test instance. The outbox stays in its default location. If the user file is absent, the server loads an existing `owner.json`. Sign-in requires a discoverable passkey. Backup enrollment requires an existing passkey. There is no recovery or Google sign-in yet.

Private keys stay with the authenticator. The browser sends a signed session cookie scoped to `/api/` with `HttpOnly`, `Secure` and `SameSite=Strict`. Tabs share the session and notify one another about sign-in and logout. The cookie name includes the UI port to avoid collisions. Cookies are still sent to matching paths on other ports of the same host, so use only trusted local services. The cookie lifetime follows the session policy. A server restart preserves unexpired authentication records. Sign out revokes the current token. The server accepts a single configured localhost UI origin for passkey ceremonies.

The browser client uses cookie authentication exclusively. It never sets an Authorization header. A request containing both the configured session cookie and a Bearer authorization header returns HTTP 400 before credential validation. Bearer credentials alone cannot authenticate a protected request.

All API writes require an exact UI Origin and an `X-Finpoise-CSRF` header. The status request and signed-out actions use the marker `bootstrap`. Status returns a session-specific value for authenticated writes. Each tab keeps that value in memory. Cross-origin scripts cannot read the response or send custom headers without CORS approval. The server also rejects writes with a conflicting `Sec-Fetch-Site` header. Keep the API same-origin.

Separate installations do not sync. A phone visiting localhost reaches the phone itself. Shared access would require one reachable HTTPS server and a plan to enroll credentials for its domain. Keep this prototype on loopback and use synthetic data only.

## Authentication expiry

Set these environment variables to positive whole seconds. Changes affect newly issued records.

| Setting | Default |
| --- | ---: |
| FINPOISE_SESSION_SECONDS | 3600 |
| FINPOISE_CEREMONY_SECONDS | 120 |
| FINPOISE_CONFIRMATION_SECONDS | 600 |
| FINPOISE_CLEANUP_SECONDS | 300 |

Workers on one host can share the same local profile directory and browser origin behind a proxy. Keep the same policy across workers. SQLite in `auth.sqlite3` checks fixed deadlines using its wall clock and consumes codes and challenges atomically. Session tokens are stored as fingerprints. Each worker deletes expired database records at startup and every five minutes by default, even without traffic. Expired records are rejected immediately and do not count toward pending request limits. Demo outbox files are separate and remain on disk. Protect the directory as sensitive server-only data. The authentication database, user records and demo messages are unencrypted. Never serve these files to the browser or commit them. Keep the database on local disk. This setup does not share authentication across hosts. Workers must also share the same portfolio database and master key.

### Signing keys

Registration codes use a separate monthly key (for example, `o202612`). SQLite stores the normalized email, request UUID, key ID, HMAC-SHA256 verifier bound to the request and address, expiry, attempts remaining and earliest resend time. Redemption clears the verifier on success or exhaustion. The demo outbox contains the readable code. Protect both the outbox and database, which also contains the HMAC keys.

Additional email confirmations use single-use HS256 tokens. The signed payload contains the request ID and expiry. A separate monthly key (for example, `c202612`) and token type distinguish confirmation codes from sessions. SQLite stores the pending address and session binding, consuming the request on the first attempt. The outbox file contains the token and remains on disk after expiration.

New sessions use HS256 JWTs containing a random session identifier and expiration. The signed header identifies the key by UTC month (for example, `k202612`). On first issuance each month, workers atomically initialize one random 256-bit key in the profile’s `auth.sqlite3`. Earlier keys only verify existing sessions. Cleanup removes a previous key once its latest issued expiration passes. The database stores these secrets unencrypted. Restrict access to the database and its backups.

A valid signature also requires an active session fingerprint for immediate revocation. The switch from bearer headers to cookies requires signing in again. Upgrade all workers together because older versions cannot validate the new format.

## Local portfolio storage

The server creates `portfolio.sqlite3` under `FINPOISE_PROFILE_DIR` (default `~/.local/state/finpoise`). Each user has a random data key wrapped by a master key. Each snapshot is a separate AES-256-GCM encrypted document containing the accounts, holdings and exact fixture market observations. The index exposes the owner UUID, snapshot number, dates, draft status, revision and format/key identifiers. Opening a snapshot authenticates its index entry. Encryption cannot detect deletion or rollback of an entire valid database.

On Unix, first startup creates a random 32-byte `portfolio.key` with mode 0600 in the profile directory. Set `FINPOISE_MASTER_KEY_FILE` to a path in a separate protected directory before first startup to isolate it from database backups. Protect the entire profile directory. Anyone who obtains both the master key and database can read the snapshots. Never commit either file. On non-Unix hosts provision the key file yourself with restrictive access controls.

**Backup and restore**. Stop all workers before copying the profile, including the user records that map passkeys to owner UUIDs. Keep the matching master key in separate secure storage. Exclude the default key file from the database backup. Restore the profile and matching key before starting any worker. A missing or incorrect key blocks startup against an existing database. Losing the key permanently loses access to the snapshots.

The Rust maintenance method `Store::rotate_master_key` takes a new, unused key path and rewraps user keys transactionally. Run offline, switch every worker to the new key path after success and keep prior keys for historical backups. There is no rotation CLI yet.

## Deep links

| Path | Destination |
| --- | --- |
| `/` | Latest overview |
| `/inventory` | Latest inventory |
| `/snapshots/2` | Overview for snapshot #2 |
| `/snapshots/2/inventory` | Inventory for snapshot #2 |
| `/profile` or `/profile/security` | Profile and security |
| `/login` or `/register` | Sign in or create an account |

Snapshot numbers match the selector and belong to the signed-in user. Selecting a snapshot or creating a copy gives it a numbered URL that stays on that snapshot as newer ones are added. The short paths load the latest snapshot when opened. A protected link returns to its destination after sign-in or registration in the same tab. History state holds the destination without putting credentials or confirmation codes in the URL.

## Inventory editor

Open **Inventory** to add an account, then add holdings from the synthetic instrument list. Manual entry works for any account, including an unconnected brokerage. The institution is optional. For an account receivable, add the private receivable instrument and enter its outstanding CAD balance. Edit the quantity or balance to update the valuation, or remove the holding.

**New snapshot** copies all accounts and holdings from the latest snapshot. Choose the same date or a later one. The snapshot number distinguishes multiple samples on a single day. The selector opens any snapshot for independent editing. Reloading opens the latest. Only the initial fixture's applicable prices and FX are available, so copies retain their original market inputs and observation dates.

Each profile starts with the synthetic fixture. Edits survive restarts and are shared across workers. Refresh before retrying a stale edit. Use synthetic values only. To run on a different port, use `FINPOISE_PORT=3301 cargo run -p finpoise-web`.

## First synthetic case

The fixed Sunday valuation uses Friday quotes and synthetic FX. It totals CAD 10,000: CAD ETF 3,000, USD stock 2,800, CAD cash 1,000, USD cash 700 and a private receivable 2,500. Later observations must be excluded. Refresh reloads the selected snapshot. Financial values are sent as decimal strings; browser conversion to Number is only for display/charting. No actual transactions occur.

Use the Allocation menu to group the portfolio by asset class, account, provider, instrument or native currency. Rust calculates each subtotal in CAD. The bar shows positive subtotals, and the list flags unpriced holdings. The account filter applies only to the holdings table.

Tests cover a fixed valuation, missing quotes, source ordering and generated conservation/permutation invariants. The crate boundary and price selection tie-breaker (date, source, ID, value) are provisional. Initial date precision is daily, with no source retrieval timestamp yet. Live data and file import are not implemented. Never use this prototype for actual financial data.
