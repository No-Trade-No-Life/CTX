CREATE TABLE IF NOT EXISTS cybion_thread_token_scopes (
    user_id TEXT NOT NULL,
    scope TEXT NOT NULL CHECK(scope IN (
        'documents:read',
        'documents:write',
        'documents:publish',
        'media:write',
        'comments:write'
    )),
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, scope)
);
CREATE INDEX IF NOT EXISTS cybion_thread_token_scopes_user_idx
    ON cybion_thread_token_scopes(user_id);
