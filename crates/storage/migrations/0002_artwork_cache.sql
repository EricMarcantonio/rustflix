-- 0002: artwork cache index. Files live in an app-managed directory; the database tracks them so
-- the cache can be size-capped and evicted independently of downloads.

CREATE TABLE IF NOT EXISTS artwork_cache (
    cache_key      TEXT PRIMARY KEY NOT NULL,
    relative_path  TEXT NOT NULL,
    size_bytes     INTEGER NOT NULL,
    last_used_unix INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_artwork_cache_last_used
    ON artwork_cache (last_used_unix);
