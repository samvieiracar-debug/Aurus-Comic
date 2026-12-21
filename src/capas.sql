CREATE TABLE IF NOT EXISTS gcd_cover_matches (
    file_id INTEGER PRIMARY KEY REFERENCES drive_files(id) ON DELETE CASCADE,
    gcd_id INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS gcd_covers (
    gcd_id INTEGER PRIMARY KEY,
    mime TEXT,
    content BLOB,
    checked_at INTEGER NOT NULL DEFAULT (unixepoch()),
    CHECK ((mime IS NULL AND content IS NULL) OR
           (mime IN ('image/jpeg','image/png','image/webp') AND content IS NOT NULL))
);
CREATE TABLE IF NOT EXISTS gcd_cover_requests (
    requested_at INTEGER NOT NULL,
    authenticated INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS gcd_cover_requests_window
ON gcd_cover_requests(authenticated,requested_at);
CREATE TABLE IF NOT EXISTS file_covers (
    file_id INTEGER PRIMARY KEY REFERENCES drive_files(id) ON DELETE CASCADE,
    version TEXT NOT NULL,
    content BLOB NOT NULL,
    page INTEGER NOT NULL CHECK(page > 0)
);
CREATE TABLE IF NOT EXISTS file_cover_failures (
    file_id INTEGER PRIMARY KEY REFERENCES drive_files(id) ON DELETE CASCADE,
    version TEXT NOT NULL,
    attempts INTEGER NOT NULL,
    reason TEXT NOT NULL,
    retry_at INTEGER NOT NULL
);
