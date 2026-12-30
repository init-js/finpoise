INSERT INTO listings (feed, exchange, symbol, alias, name, currency, security_type, isin, active)
VALUES (?, ?, ?, ?, ?, ?, ?, ?, 1)
ON CONFLICT (exchange, alias) DO UPDATE SET
    symbol = excluded.symbol,
    name = excluded.name,
    currency = excluded.currency,
    security_type = excluded.security_type,
    isin = excluded.isin,
    active = 1
