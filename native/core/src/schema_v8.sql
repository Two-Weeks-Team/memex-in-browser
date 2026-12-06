CREATE TABLE mcp_grants (
    id TEXT PRIMARY KEY,
    token_digest BLOB NOT NULL UNIQUE CHECK(length(token_digest)=32),
    client_name TEXT NOT NULL,
    destination TEXT NOT NULL,
    external INTEGER NOT NULL CHECK(external IN (0,1)),
    tools TEXT NOT NULL,
    revoked INTEGER NOT NULL DEFAULT 0 CHECK(revoked IN (0,1))
);
CREATE TABLE mcp_record_scope (
    grant_id TEXT NOT NULL REFERENCES mcp_grants(id),
    record_id TEXT NOT NULL,
    PRIMARY KEY (grant_id, record_id)
) WITHOUT ROWID;
CREATE TABLE mcp_exposures (
    id INTEGER PRIMARY KEY,
    grant_id TEXT NOT NULL REFERENCES mcp_grants(id),
    tool TEXT NOT NULL,
    record_ids TEXT NOT NULL,
    outcome TEXT NOT NULL,
    occurred_at TEXT NOT NULL,
    payload_sha256 TEXT
);
CREATE TABLE mcp_handoffs (
    id TEXT PRIMARY KEY,
    grant_id TEXT NOT NULL REFERENCES mcp_grants(id),
    question TEXT NOT NULL,
    expires INTEGER NOT NULL
);
CREATE TRIGGER remove_deleted_page_grants AFTER DELETE ON pages
BEGIN
    DELETE FROM mcp_record_scope WHERE record_id='page:' || old.id;
END;

CREATE TABLE validation_runs (
    id TEXT PRIMARY KEY,
    objective TEXT NOT NULL,
    candidate TEXT NOT NULL,
    started_at TEXT NOT NULL,
    state TEXT NOT NULL,
    summary TEXT NOT NULL,
    search_text TEXT NOT NULL
);
CREATE TABLE validation_events (
    run_id TEXT NOT NULL REFERENCES validation_runs(id) ON DELETE CASCADE,
    sequence INTEGER NOT NULL,
    data TEXT NOT NULL,
    PRIMARY KEY (run_id, sequence)
) WITHOUT ROWID;
CREATE TRIGGER remove_deleted_run_grants AFTER DELETE ON validation_runs
BEGIN
    DELETE FROM mcp_record_scope WHERE record_id='run:' || old.id;
END;
