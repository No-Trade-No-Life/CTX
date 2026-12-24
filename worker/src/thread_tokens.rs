//! Cybion Thread Token scope authorization and `/.well-known/agent.md` guide.
use std::collections::HashSet;

use base64::Engine;
use serde::Serialize;
use serde_json::Value;

use crate::db::Db;
use crate::http::ApiError;

pub const CYBION_ISSUER: &str = "https://cybion.ntnl.io";
pub const CYBION_JWKS_URL: &str = "https://cybion.ntnl.io/.well-known/jwks.json";
pub const DEFAULT_PUBLIC_ORIGIN: &str = "https://docs.ntnl.io";

pub const SCOPE_DOCUMENTS_READ: &str = "documents:read";
pub const SCOPE_DOCUMENTS_WRITE: &str = "documents:write";
pub const SCOPE_DOCUMENTS_PUBLISH: &str = "documents:publish";
pub const SCOPE_MEDIA_WRITE: &str = "media:write";
pub const SCOPE_COMMENTS_WRITE: &str = "comments:write";

pub const ALL_SCOPES: &[&str] = &[
    SCOPE_DOCUMENTS_READ,
    SCOPE_DOCUMENTS_WRITE,
    SCOPE_DOCUMENTS_PUBLISH,
    SCOPE_MEDIA_WRITE,
    SCOPE_COMMENTS_WRITE,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequiredScope {
    /// Allowed when the user has enabled at least one Cybion thread token scope.
    Any,
    /// Allowed only when the user has explicitly enabled this scope.
    Scope(&'static str),
    /// Never accessible to Cybion thread tokens.
    Denied,
}

#[derive(Clone, Debug, Serialize)]
pub struct CybionThreadTokenSettings {
    pub issuer: String,
    pub agent_guide_url: String,
    pub available_scopes: Vec<String>,
    pub scopes: Vec<String>,
    pub updated_at: Option<i64>,
}

/// Cheap routing check on the unverified JWT payload `iss`. Never trusted on
/// its own: signature, `iss`, `exp`, `nbf`, `sub`, and `user_id` are verified
/// by `auth::verify_thread_token`.
pub fn looks_like_thread_token(token: &str, issuer: &str) -> bool {
    let mut segments = token.split('.');
    let (Some(_header), Some(payload), Some(_sig), None) =
        (segments.next(), segments.next(), segments.next(), segments.next())
    else {
        return false;
    };
    let Ok(bytes) = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload) else {
        return false;
    };
    serde_json::from_slice::<Value>(&bytes)
        .ok()
        .and_then(|claims| {
            claims
                .get("iss")
                .and_then(Value::as_str)
                .map(|iss| iss.trim_end_matches('/') == issuer.trim_end_matches('/'))
        })
        .unwrap_or(false)
}

pub fn normalize_scopes(raw: Vec<String>) -> std::result::Result<Vec<String>, ApiError> {
    let mut requested = HashSet::with_capacity(raw.len());
    for scope in raw {
        let trimmed = scope.trim();
        if !ALL_SCOPES.contains(&trimmed) {
            return Err(ApiError::BadRequest(format!(
                "unknown Cybion thread token scope: {trimmed}"
            )));
        }
        requested.insert(trimmed.to_owned());
    }
    Ok(ALL_SCOPES
        .iter()
        .filter(|scope| requested.contains(**scope))
        .map(|scope| (*scope).to_owned())
        .collect())
}

/// Maps `/api/v1/{rest}` endpoints to the Cybion thread token scope required.
pub fn required_scope(method: &str, rest: &str) -> RequiredScope {
    let segments: Vec<&str> = rest
        .trim_matches('/')
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    match (method, segments.as_slice()) {
        ("GET", ["me"]) => RequiredScope::Any,

        ("GET", ["documents"])
        | ("GET", ["documents", _])
        | ("GET", ["documents", _, "publication"])
        | ("GET", ["documents", _, "readers"]) => RequiredScope::Scope(SCOPE_DOCUMENTS_READ),

        ("POST", ["documents"])
        | ("PUT", ["documents", _])
        | ("DELETE", ["documents", _])
        | ("POST", ["documents", _, "move"])
        | ("POST", ["documents", _, "ai"])
        | ("POST", ["profile-document"]) => RequiredScope::Scope(SCOPE_DOCUMENTS_WRITE),

        ("POST", ["documents", _, "publish"])
        | ("POST", ["documents", _, "unpublish"])
        | ("PUT", ["documents", _, "visibility"])
        | ("PUT", ["documents", _, "publication"])
        | ("PUT", ["documents", _, "readers", _])
        | ("DELETE", ["documents", _, "readers", _]) => {
            RequiredScope::Scope(SCOPE_DOCUMENTS_PUBLISH)
        }

        ("POST", ["media"]) | ("POST", ["media", "generate"]) | ("POST", ["media", "suggest-prompt"]) => {
            RequiredScope::Scope(SCOPE_MEDIA_WRITE)
        }

        ("POST", ["public-documents", _, "comments"]) => {
            RequiredScope::Scope(SCOPE_COMMENTS_WRITE)
        }

        _ => RequiredScope::Denied,
    }
}

pub async fn authorize(
    db: &Db,
    user_id: &str,
    method: &str,
    rest: &str,
    public_origin: &str,
) -> std::result::Result<(), ApiError> {
    let origin = normalized_origin(public_origin);
    match required_scope(method, rest) {
        RequiredScope::Denied => Err(ApiError::Forbidden(
            "Cybion thread tokens cannot access this endpoint".to_owned(),
        )),
        RequiredScope::Any => {
            if !db.has_any_cybion_thread_token_scope(user_id).await? {
                return Err(ApiError::Forbidden(format!(
                    "Cybion thread token access is not enabled for this user; configure allowed scopes at {origin}/settings/cybion"
                )));
            }
            Ok(())
        }
        RequiredScope::Scope(scope) => {
            if !db.has_cybion_thread_token_scope(user_id, scope).await? {
                return Err(ApiError::Forbidden(format!(
                    "Cybion thread token is missing required scope \"{scope}\"; enable it at {origin}/settings/cybion"
                )));
            }
            Ok(())
        }
    }
}

pub async fn read_settings(
    db: &Db,
    user_id: &str,
    issuer: &str,
    public_origin: &str,
) -> std::result::Result<CybionThreadTokenSettings, ApiError> {
    let rows = db.list_cybion_thread_token_scopes(user_id).await?;
    let updated_at = rows.iter().map(|(_, updated)| *updated).max();
    let enabled: HashSet<String> = rows.into_iter().map(|(scope, _)| scope).collect();
    let scopes = ALL_SCOPES
        .iter()
        .filter(|scope| enabled.contains(**scope))
        .map(|scope| (*scope).to_owned())
        .collect();
    let origin = normalized_origin(public_origin);
    Ok(CybionThreadTokenSettings {
        issuer: issuer.to_owned(),
        agent_guide_url: format!("{origin}/.well-known/agent.md"),
        available_scopes: ALL_SCOPES.iter().map(|scope| (*scope).to_owned()).collect(),
        scopes,
        updated_at,
    })
}

pub fn normalized_origin(public_origin: &str) -> &str {
    let trimmed = public_origin.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        DEFAULT_PUBLIC_ORIGIN
    } else {
        trimmed
    }
}

pub fn render_agent_guide(public_origin: &str, issuer: &str) -> String {
    let origin = normalized_origin(public_origin);
    format!(
        r##"# Docs Agent API Guide

Docs (`{origin}`, also reachable at `https://ctx.ntnl.io`) is an AI-native Markdown publishing service. Cybion Threads can call Docs's HTTP API on behalf of their owning user using a short-lived Cybion Thread Token — no static API key is needed.

## Authentication

1. Mint a fresh Cybion Thread Token by calling `create_thread_token`.
   - Issuer (`iss`): `{issuer}`
   - Claims verified by Docs: EdDSA signature against `{issuer}/.well-known/jwks.json`, `iss`, `exp`, `sub` (Thread ID), and `user_id` (owning Auth Mini user ID).
   - Tokens expire in **60 seconds**. Always mint a fresh token right before each request; never cache or persist it.
2. Send the token in the `Authorization` header:

```text
Authorization: Bearer <thread_token>
```

## Authorization & Scopes

All scopes are **disabled by default** for every user. Before an Agent can call Docs on a user's behalf, the user must enable the needed scopes at:

- `{origin}/settings/cybion`

| Scope | Purpose | Allowed endpoints |
| --- | --- | --- |
| `documents:read` | List and read your documents, revisions, publication time, readers, and private published documents | `GET /api/v1/documents`, `GET /api/v1/documents/{{id}}`, `GET /api/v1/documents/{{id}}/publication`, `GET /api/v1/documents/{{id}}/readers`, `GET /api/public/documents/{{id}}` (for private documents) |
| `documents:write` | Create, edit, move, and delete documents, open your profile document, and trigger AI metadata/translation tasks | `POST /api/v1/documents`, `PUT /api/v1/documents/{{id}}`, `DELETE /api/v1/documents/{{id}}`, `POST /api/v1/documents/{{id}}/move`, `POST /api/v1/documents/{{id}}/ai`, `POST /api/v1/profile-document` |
| `documents:publish` | Publish documents (`public` / `private`), edit publication time, and grant or revoke private readers | `POST /api/v1/documents/{{id}}/publish`, `POST /api/v1/documents/{{id}}/unpublish`, `PUT /api/v1/documents/{{id}}/visibility`, `PUT /api/v1/documents/{{id}}/publication`, `PUT /api/v1/documents/{{id}}/readers/{{user_id}}`, `DELETE /api/v1/documents/{{id}}/readers/{{user_id}}` |
| `media:write` | Upload or AI-generate PNG, JPEG, GIF, or WebP images for embedding in Markdown | `POST /api/v1/media`, `POST /api/v1/media/generate`, `POST /api/v1/media/suggest-prompt` |
| `comments:write` | Post comments on published documents | `POST /api/v1/public-documents/{{id}}/comments` |

Additional rules:

- `GET /api/v1/me` succeeds whenever **at least one** scope is enabled for the user.
- Public read routes require no authentication: `GET /llms.txt`, `GET /p/{{id}}.md`, `GET /api/public/documents/{{id}}` (when `public`), and `GET /api/public/users/{{owner_id}}/profile`.
- High-privilege control planes are **never** accessible to Thread Tokens: `/api/v1/settings/*`, `/api/v1/api-keys*`, `/api/v1/setup`, and `/api/v1/admin/*`.

## Common Workflows

### 1. Check current user identity

Requires at least one enabled scope:

```bash
curl --fail-with-body "{origin}/api/v1/me" \
  -H "Authorization: Bearer $THREAD_TOKEN"
```

### 2. List and read your documents (`documents:read`)

```bash
curl --fail-with-body "{origin}/api/v1/documents" \
  -H "Authorization: Bearer $THREAD_TOKEN"

curl --fail-with-body "{origin}/api/v1/documents/$DOCUMENT_ID" \
  -H "Authorization: Bearer $THREAD_TOKEN"
```

### 3. Create or update a document (`documents:write`)

Create a new document (optional `parent_id` nests it under an existing document; `source_language` defaults to `und`):

```bash
curl --fail-with-body -X POST "{origin}/api/v1/documents" \
  -H "Authorization: Bearer $THREAD_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{{"title":"Release Notes","content":"# Release Notes\n\nSummary here.","source_language":"zh-CN"}}'
```

Save a new immutable revision to an existing document:

```bash
curl --fail-with-body -X PUT "{origin}/api/v1/documents/$DOCUMENT_ID" \
  -H "Authorization: Bearer $THREAD_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{{"title":"Release Notes","content":"# Release Notes\n\nUpdated body.","message":"Update summary"}}'
```

Move or delete a document:

```bash
curl --fail-with-body -X POST "{origin}/api/v1/documents/$DOCUMENT_ID/move" \
  -H "Authorization: Bearer $THREAD_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{{"parent_id":null,"after_id":null}}'

curl --fail-with-body -X DELETE "{origin}/api/v1/documents/$DOCUMENT_ID" \
  -H "Authorization: Bearer $THREAD_TOKEN"
```

### 4. Publish a document and manage readers (`documents:publish`)

`visibility` must be `"public"` (visible at `{origin}/p/<id>`) or `"private"` (visible only to you and granted readers):

```bash
curl --fail-with-body -X POST "{origin}/api/v1/documents/$DOCUMENT_ID/publish" \
  -H "Authorization: Bearer $THREAD_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{{"visibility":"private"}}'

# Grant or revoke a private reader by Auth Mini user_id
curl --fail-with-body -X PUT "{origin}/api/v1/documents/$DOCUMENT_ID/readers/$READER_USER_ID" \
  -H "Authorization: Bearer $THREAD_TOKEN"

curl --fail-with-body -X DELETE "{origin}/api/v1/documents/$DOCUMENT_ID/readers/$READER_USER_ID" \
  -H "Authorization: Bearer $THREAD_TOKEN"
```

### 5. Upload an image (`media:write`)

Send raw PNG, JPEG, GIF, or WebP bytes (up to 10 MiB); returns `{{"id":"...","url":"{origin}/media/..."}}` for Markdown embedding:

```bash
curl --fail-with-body -X POST "{origin}/api/v1/media" \
  -H "Authorization: Bearer $THREAD_TOKEN" \
  -H "Content-Type: image/png" \
  --data-binary @diagram.png
```

### 6. Post a comment on a published document (`comments:write`)

```bash
curl --fail-with-body -X POST "{origin}/api/v1/public-documents/$DOCUMENT_ID/comments" \
  -H "Authorization: Bearer $THREAD_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{{"language":"zh-CN","content":"Looks good!"}}'
```

## Error Handling

Errors use the JSON shape `{{"error":"..."}}`:

- `401 Unauthorized` — Token is invalid or expired. Call `create_thread_token` to mint a fresh token and retry once.
- `403 Forbidden` — The user has not granted the required scope (the error message names the missing scope) or the endpoint is off-limits to Thread Tokens. Ask the user to enable the needed scope at `{origin}/settings/cybion`.
- `404 Not Found` — The target document, reader, or resource does not exist or does not belong to the user.
"##
    )
}
