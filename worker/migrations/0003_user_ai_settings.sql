CREATE TABLE IF NOT EXISTS user_ai_settings (
    user_id TEXT PRIMARY KEY NOT NULL,
    model TEXT NOT NULL DEFAULT '',
    image_model TEXT NOT NULL DEFAULT '',
    api_key TEXT NOT NULL DEFAULT '',
    updated_at INTEGER NOT NULL
);

INSERT OR IGNORE INTO user_ai_settings(user_id, model, image_model, api_key, updated_at)
SELECT
    root.value,
    COALESCE((SELECT value FROM app_meta WHERE key = 'ai_model'), ''),
    COALESCE((SELECT value FROM app_meta WHERE key = 'ai_image_model'), ''),
    key_meta.value,
    CAST(strftime('%s', 'now') AS INTEGER)
FROM app_meta AS root
JOIN app_meta AS key_meta ON key_meta.key = 'ai_api_key'
WHERE root.key = 'root_user_id'
  AND TRIM(root.value) != ''
  AND TRIM(key_meta.value) != '';

DELETE FROM app_meta WHERE key IN ('ai_base_url', 'ai_model', 'ai_image_model', 'ai_api_key');
