# Finpoise roadmap

Finpoise runs on localhost with synthetic portfolios. Encrypted inventory edits survive restarts. Keep real financial data out until authentication, portfolio authorization and encrypted persistence are in place and tested.

## Next up

### Passkey management

- [ ] Show each passkey under **Profile → Security** with a recognizable label, creation date and last use. Show “Unknown” for unavailable history.
- [ ] Add a trash icon with an accessible label and a confirmation step. Explain that removing a passkey from Finpoise leaves the device’s copy in place.
- [ ] Decide how to prevent lockout. One option is to require fresh verification with a different passkey before removal. Decide which active sessions to revoke.
- [ ] Test cancellation, removal, rejection of a removed credential and protection of the last usable passkey.

### Navigation

- [x] Give Overview, Inventory, registration and profile settings distinct URLs.
- [x] Support direct links, refresh, Back and Forward. Preserve the intended destination through sign-in without putting credentials or confirmation codes in URLs.

### Encrypted user settings

- [ ] Define which settings belong to the user and how to migrate existing profile data.
- [ ] Choose how to protect, rotate and recover encryption keys. Document what happens when a user replaces a passkey.
- [ ] Encrypt settings per user and test restart, tampering and isolation between users.

### Maintenance CLI

- [x] Rebuild, search and inspect a local EODHD listing catalogue with explicit network access and offline replay.
- [ ] Add a read-only command to list users in the selected profile store. Exclude credentials, signing keys, session tokens and confirmation codes.
- [ ] Test empty and populated stores and reads while the web server is running.

## Before using real portfolios

- [ ] Enforce portfolio and brokerage connection permissions on every read and write.
- [x] Implement AES-256-GCM snapshot storage and per-user key wrapping. Test nonce handling, metadata tampering, unsupported algorithm IDs and master key rotation.
- [x] Persist encrypted accounts, holdings and snapshots with provenance. Test backup, restore and isolation between users.
- [ ] Protect signing keys independently of the database and define account recovery.
- [ ] Keep a separate synthetic demo and run the Rust and browser regression suites in CI.

## Holdings and valuation

- [x] Search the local catalogue from Add holding. Distinguish catalogue and private instruments with the same ticker and record optional manual prices.
- [ ] Reconcile listing identity across provider changes, ticker changes and ticker reuse.
- [ ] Validate all fields and reject conflicting listings atomically in a future CSV importer.
- [ ] Save pool earmarks with each snapshot. Test that reallocating shares between pools preserves total value and leaves earlier snapshots unchanged.
- [ ] Import accounts and positions from synthetic files. Preserve stable account and instrument IDs across snapshots.
- [ ] Record retrieval times, price kinds and source history. Preserve the inputs needed to reproduce a saved valuation.
- [ ] Add manual price entry and a Bank of Canada FX adapter. Keep good observations on refresh failure and flag missing or stale inputs.
- [ ] Verify authorized read-only access for Wealthsimple and Qtrade before automating acquisition.

## Later

- [ ] Review vertical spacing across pages. Keep investment names and descriptions on one line where space allows.
- [ ] Explore editing a holding by selecting its title or numbers in place of separate Edit buttons. Preserve keyboard access and visible focus.
- [ ] Replace the local test outbox with real email delivery and verification. Clean up expired demo messages.
- [ ] Evaluate linking Google sign-in to an existing profile with explicit proof of account control.
- [ ] Plan shared HTTPS access from multiple devices.
- [ ] Revisit the [planner backlog](docs/architecture.md#7-planner-backlog-not-part-of-initial-dashboard).

## Completed

- [x] Synthetic CAD valuation dashboard, allocation views, inventory editor and snapshots.
- [x] Separate user profiles, multiple passkeys, registration codes and local email confirmation.
- [x] HttpOnly sessions, CSRF protection, monthly signing key rotation and expired-record cleanup.
- [x] Rust regression tests and Playwright coverage for authentication and inventory isolation.

See the [README](README.md) for setup and testing and the [architecture notes](docs/architecture.md) for design decisions.
