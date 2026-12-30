SELECT symbol, alias, exchange, name, currency, security_type, isin
FROM listings
WHERE active AND ?1 <> ''
  AND (?2 IS NULL OR exchange = ?2 COLLATE NOCASE)
  AND (?3 IS NULL OR currency = ?3 COLLATE NOCASE)
  AND (instr(lower(symbol), ?1) = 1 OR instr(lower(alias), ?1) = 1
       OR instr(lower(name), ?1) OR lower(isin) = ?1)
ORDER BY CASE
    WHEN lower(symbol) = ?1 OR lower(alias) = ?1 OR lower(isin) = ?1 THEN 0
    WHEN instr(lower(symbol), ?1) = 1 OR instr(lower(alias), ?1) = 1 THEN 1
    ELSE 2 END,
    CASE exchange WHEN 'TSX' THEN 0 WHEN 'TSXV' THEN 1 ELSE 2 END,
    length(symbol), symbol, exchange
LIMIT ?4
