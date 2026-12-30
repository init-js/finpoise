PRAGMA main.journal_mode = DELETE;
PRAGMA cache.journal_mode = DELETE;
CREATE TABLE IF NOT EXISTS cache.responses (
    feed TEXT PRIMARY KEY, fetched TEXT NOT NULL, body BLOB NOT NULL
);
CREATE TABLE IF NOT EXISTS directories (
    feed TEXT PRIMARY KEY, fetched TEXT NOT NULL, rebuilt TEXT NOT NULL, cached_bytes INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS listings (
    id INTEGER PRIMARY KEY,
    feed TEXT NOT NULL, exchange TEXT NOT NULL,
    symbol TEXT NOT NULL, alias TEXT NOT NULL, name TEXT NOT NULL,
    currency TEXT NOT NULL, security_type TEXT NOT NULL, isin TEXT,
    active INTEGER NOT NULL CHECK(active IN (0,1)),
    UNIQUE(exchange,alias)
);
