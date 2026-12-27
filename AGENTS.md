# Finpoise
- Keep financial computations deterministic in Rust and pass dates explicitly.
- Preserve data provenance; use decimal money and quantity values.
- Test invariants using proptest and immutable synthetic regression fixtures.
- Use traits at replaceable I/O boundaries, not for every domain object.
- Never commit real data, account identifiers, credentials, or live provider responses.
- The first dashboard is localhost-only and fixture-only. Do not expose real data before implementing authentication, authorization and encrypted persistence.
