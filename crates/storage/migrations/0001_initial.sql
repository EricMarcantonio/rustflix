-- 0001: server profiles, library + metadata cache, download jobs, offline catalogue, settings.

CREATE TABLE IF NOT EXISTS server_profiles (
    id                  TEXT PRIMARY KEY NOT NULL,
    name                TEXT NOT NULL,
    base_url            TEXT NOT NULL,
    user_id             TEXT,
    user_name           TEXT,
    insecure_http_ack   INTEGER NOT NULL DEFAULT 0,
    last_connected_unix INTEGER,
    created_at_unix     INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS libraries (
    server_id       TEXT NOT NULL,
    id              TEXT NOT NULL,
    name            TEXT NOT NULL,
    collection_type TEXT,
    image_tag       TEXT,
    fetched_at_unix INTEGER NOT NULL,
    PRIMARY KEY (server_id, id)
);

CREATE TABLE IF NOT EXISTS media_items (
    server_id       TEXT NOT NULL,
    item_id         TEXT NOT NULL,
    payload         TEXT NOT NULL,
    fetched_at_unix INTEGER NOT NULL,
    PRIMARY KEY (server_id, item_id)
);

CREATE INDEX IF NOT EXISTS idx_media_items_fetched
    ON media_items (server_id, fetched_at_unix);

CREATE TABLE IF NOT EXISTS download_jobs (
    id              TEXT PRIMARY KEY NOT NULL,
    server_id       TEXT NOT NULL,
    item_id         TEXT NOT NULL,
    item_name       TEXT NOT NULL,
    state           TEXT NOT NULL,
    payload         TEXT NOT NULL,
    created_at_unix INTEGER NOT NULL,
    updated_at_unix INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_download_jobs_state
    ON download_jobs (state);

CREATE TABLE IF NOT EXISTS offline_media (
    server_id          TEXT NOT NULL,
    item_id            TEXT NOT NULL,
    name               TEXT NOT NULL,
    file_path          TEXT NOT NULL,
    size_bytes         INTEGER NOT NULL,
    payload            TEXT NOT NULL,
    downloaded_at_unix INTEGER NOT NULL,
    PRIMARY KEY (server_id, item_id)
);

CREATE TABLE IF NOT EXISTS user_settings (
    key   TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
);
