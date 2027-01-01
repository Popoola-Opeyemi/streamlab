BEGIN;
CREATE TABLE IF NOT EXISTS videos (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    path TEXT GENERATED ALWAYS AS (printf('camera-%02d', id)) STORED UNIQUE,
    filename TEXT NOT NULL,
    camera_name TEXT NOT NULL,
    stored_filename TEXT NOT NULL UNIQUE,
    duration_seconds REAL NOT NULL,
    width INTEGER NOT NULL,
    height INTEGER NOT NULL,
    fps REAL NOT NULL,
    video_codec TEXT NOT NULL,
    audio_codec TEXT,
    size_bytes INTEGER NOT NULL,
    thumbnail_path TEXT NOT NULL,
    mode TEXT NOT NULL DEFAULT 'continuous' CHECK(mode IN ('continuous','on_demand')),
    compatibility_conversion INTEGER NOT NULL DEFAULT 0,
    convert_audio INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE TABLE IF NOT EXISTS pending_deletions (media_key TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    advertised_host TEXT NOT NULL
);
PRAGMA user_version = 1;
COMMIT;
