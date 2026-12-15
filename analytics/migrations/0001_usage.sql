-- One last-seen row per reporting installation. The public API exposes no reads.
CREATE TABLE installs (
    key_hash TEXT PRIMARY KEY,
    os TEXT NOT NULL,
    version TEXT NOT NULL,
    last_seen INTEGER NOT NULL
) WITHOUT ROWID;

CREATE VIEW usage_summary AS
SELECT count(*) FILTER (WHERE last_seen >= unixepoch() - 1200) AS running_20m,
       count(*) FILTER (WHERE last_seen >= unixepoch() - 86400) AS active_24h,
       count(*) FILTER (WHERE last_seen >= unixepoch() - 604800) AS active_7d,
       count(*) AS active_30d
FROM installs WHERE last_seen >= unixepoch() - 2592000;

CREATE VIEW usage_by_release AS
SELECT os, version, count(*) AS active_30d
FROM installs WHERE last_seen >= unixepoch() - 2592000
GROUP BY os, version ORDER BY active_30d DESC;
