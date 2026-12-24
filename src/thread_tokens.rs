//! Cybion Thread Token verification, per-user scope authorization, and the
//! `/.well-known/agent.md` guide for Agents calling Docs on a user's behalf.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use axum::http::Method;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::Serialize;
use serde_json::Value;
use tokio::sync::RwLock;

use crate::{db::Database, web::ApiError};

pub const CYBION_ISSUER: &str = "https://cybion.ntnl.io";
pub const CYBION_JWKS_URL: &str = "https://cybion.ntnl.io/.well-known/jwks.json";
pub const DEFAULT_PUBLIC_ORIGIN: &str = "https://docs.ntnl.io";
const REFRESH_FLOOR_SECONDS: i64 = 15;
const JWKS_TIMEOUT: Duration = Duration::from_secs(5);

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedThreadToken {
    pub thread_id: String,
    pub user_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequiredScope {
    Any,
    Scope(&'static str),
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

#[derive(Debug, Default)]
struct CachedKeys {
    keys: HashMap<String, VerifyingKey>,
    attempted_at: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct ThreadTokenVerifier {
    issuer: String,
    jwks_url: Option<String>,
    http: reqwest::Client,
    cached: Arc<RwLock<CachedKeys>>,
}

impl Default for ThreadTokenVerifier {
    fn default() -> Self {
        Self::new()
    }
}

impl ThreadTokenVerifier {
    #[must_use]
    pub fn new() -> Self {
        Self::with_jwks_url(CYBION_ISSUER, CYBION_JWKS_URL)
    }

    #[must_use]
    pub fn with_jwks_url(issuer: impl Into<String>, jwks_url: impl Into<String>) -> Self {
        let http = reqwest::Client::builder()
            .timeout(JWKS_TIMEOUT)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            issuer: issuer.into(),
            jwks_url: Some(jwks_url.into()),
            http,
            cached: Arc::new(RwLock::new(CachedKeys::default())),
        }
    }

    #[cfg(test)]
    #[must_use]
    pub fn pinned(keys: HashMap<String, VerifyingKey>) -> Self {
        Self {
            issuer: CYBION_ISSUER.to_owned(),
            jwks_url: None,
            http: reqwest::Client::new(),
            cached: Arc::new(RwLock::new(CachedKeys {
                keys,
                attempted_at: None,
            })),
        }
    }

    #[must_use]
    pub fn issuer(&self) -> &str {
        &self.issuer
    }

    #[must_use]
    pub fn looks_like_thread_token(&self, token: &str) -> bool {
        let mut segments = token.split('.');
        let (Some(_header), Some(payload), Some(_sig), None) = (
            segments.next(),
            segments.next(),
            segments.next(),
            segments.next(),
        ) else {
            return false;
        };
        decode_json(payload)
            .ok()
            .and_then(|claims| {
                claims
                    .get("iss")
                    .and_then(Value::as_str)
                    .map(|iss| iss.trim_end_matches('/') == self.issuer.trim_end_matches('/'))
            })
            .unwrap_or(false)
    }

    pub async fn verify(&self, token: &str) -> Result<VerifiedThreadToken, ApiError> {
        let parsed = ParsedToken::parse(token)?;
        let public_key = self.key(&parsed.kid).await?;
        let signature = Signature::from_bytes(&parsed.signature);
        public_key
            .verify(parsed.signing_input.as_bytes(), &signature)
            .map_err(|_| ApiError::unauthorized("invalid Cybion thread token signature"))?;

        if parsed
            .claims
            .get("iss")
            .and_then(Value::as_str)
            .map(|iss| iss.trim_end_matches('/'))
            != Some(self.issuer.trim_end_matches('/'))
        {
            return Err(ApiError::unauthorized("invalid Cybion thread token issuer"));
        }
        let now = chrono::Utc::now().timestamp();
        let exp = parsed
            .claims
            .get("exp")
            .and_then(Value::as_i64)
            .ok_or_else(|| ApiError::unauthorized("Cybion thread token is missing exp"))?;
        if exp <= now {
            return Err(ApiError::unauthorized(
                "Cybion thread token has expired; mint a fresh token with create_thread_token",
            ));
        }
        if let Some(nbf) = parsed.claims.get("nbf").and_then(Value::as_i64)
            && nbf > now
        {
            return Err(ApiError::unauthorized(
                "Cybion thread token is not valid yet",
            ));
        }
        let thread_id = parsed
            .claims
            .get("sub")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| ApiError::unauthorized("Cybion thread token is missing sub"))?
            .to_owned();
        let user_id = parsed
            .claims
            .get("user_id")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| ApiError::unauthorized("Cybion thread token is missing user_id"))?
            .to_owned();
        Ok(VerifiedThreadToken { thread_id, user_id })
    }

    async fn key(&self, kid: &str) -> Result<VerifyingKey, ApiError> {
        if let Some(key) = self.cached.read().await.keys.get(kid).copied() {
            return Ok(key);
        }
        let refresh_result = self.refresh().await;
        if let Some(key) = self.cached.read().await.keys.get(kid).copied() {
            return Ok(key);
        }
        if let Err(error) = refresh_result
            && self.cached.read().await.keys.is_empty()
        {
            return Err(error);
        }
        Err(ApiError::unauthorized(
            "unknown Cybion thread token signing key",
        ))
    }

    async fn refresh(&self) -> Result<(), ApiError> {
        let Some(url) = self.jwks_url.as_deref() else {
            return Ok(());
        };
        let now = chrono::Utc::now().timestamp();
        {
            let cached = self.cached.read().await;
            if let Some(attempted_at) = cached.attempted_at
                && now - attempted_at < REFRESH_FLOOR_SECONDS
            {
                return Ok(());
            }
        }
        self.cached.write().await.attempted_at = Some(now);
        let response = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|_| ApiError::unavailable("Cybion JWKS is unavailable"))?;
        if !response.status().is_success() {
            return Err(ApiError::unavailable("Cybion JWKS is unavailable"));
        }
        let document: Value = response
            .json()
            .await
            .map_err(|_| ApiError::unavailable("Cybion JWKS is unavailable"))?;
        let keys = parse_jwks(&document);
        if keys.is_empty() {
            return Err(ApiError::unavailable(
                "Cybion JWKS contains no Ed25519 keys",
            ));
        }
        self.cached.write().await.keys = keys;
        Ok(())
    }
}

struct ParsedToken {
    kid: String,
    signing_input: String,
    signature: [u8; 64],
    claims: Value,
}

impl ParsedToken {
    fn parse(token: &str) -> Result<Self, ApiError> {
        let mut segments = token.split('.');
        let (Some(header), Some(payload), Some(signature), None) = (
            segments.next(),
            segments.next(),
            segments.next(),
            segments.next(),
        ) else {
            return Err(ApiError::unauthorized("invalid Cybion thread token format"));
        };
        let header_json = decode_json(header)?;
        if header_json.get("alg").and_then(Value::as_str) != Some("EdDSA") {
            return Err(ApiError::unauthorized(
                "unsupported Cybion thread token algorithm",
            ));
        }
        let kid = header_json
            .get("kid")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| ApiError::unauthorized("Cybion thread token is missing kid"))?
            .to_owned();
        let claims = decode_json(payload)?;
        let signature_bytes = URL_SAFE_NO_PAD
            .decode(signature)
            .map_err(|_| ApiError::unauthorized("invalid Cybion thread token signature"))?;
        let signature: [u8; 64] = signature_bytes
            .try_into()
            .map_err(|_| ApiError::unauthorized("invalid Cybion thread token signature length"))?;
        Ok(Self {
            kid,
            signing_input: format!("{header}.{payload}"),
            signature,
            claims,
        })
    }
}

fn decode_json(segment: &str) -> Result<Value, ApiError> {
    let bytes = URL_SAFE_NO_PAD
        .decode(segment)
        .map_err(|_| ApiError::unauthorized("invalid Cybion thread token encoding"))?;
    serde_json::from_slice(&bytes)
        .map_err(|_| ApiError::unauthorized("invalid Cybion thread token payload"))
}

fn parse_jwks(document: &Value) -> HashMap<String, VerifyingKey> {
    let mut keys = HashMap::new();
    let Some(items) = document.get("keys").and_then(Value::as_array) else {
        return keys;
    };
    for item in items {
        if item.get("kty").and_then(Value::as_str) != Some("OKP")
            || item.get("crv").and_then(Value::as_str) != Some("Ed25519")
        {
            continue;
        }
        let (Some(kid), Some(x)) = (
            item.get("kid").and_then(Value::as_str),
            item.get("x").and_then(Value::as_str),
        ) else {
            continue;
        };
        if let Ok(bytes) = URL_SAFE_NO_PAD.decode(x)
            && let Ok(raw) = <[u8; 32]>::try_from(bytes)
            && let Ok(key) = VerifyingKey::from_bytes(&raw)
        {
            keys.insert(kid.to_owned(), key);
        }
    }
    keys
}

pub fn normalize_scopes(raw: Vec<String>) -> Result<Vec<String>, ApiError> {
    let mut requested = HashSet::with_capacity(raw.len());
    for scope in raw {
        let trimmed = scope.trim();
        if !ALL_SCOPES.contains(&trimmed) {
            return Err(ApiError::bad_request(format!(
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

#[must_use]
pub fn required_scope(method: &Method, path: &str) -> RequiredScope {
    let segments: Vec<&str> = path
        .trim_matches('/')
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    match (method, segments.as_slice()) {
        (&Method::GET, ["api", "v1", "me"]) => RequiredScope::Any,

        (&Method::GET, ["api", "v1", "documents"])
        | (&Method::GET, ["api", "v1", "documents", _])
        | (&Method::GET, ["api", "v1", "documents", _, "publication"])
        | (&Method::GET, ["api", "v1", "documents", _, "readers"]) => {
            RequiredScope::Scope(SCOPE_DOCUMENTS_READ)
        }

        (&Method::POST, ["api", "v1", "documents"])
        | (&Method::PUT, ["api", "v1", "documents", _])
        | (&Method::DELETE, ["api", "v1", "documents", _])
        | (&Method::POST, ["api", "v1", "documents", _, "move"])
        | (&Method::POST, ["api", "v1", "documents", _, "ai"])
        | (&Method::POST, ["api", "v1", "profile-document"]) => {
            RequiredScope::Scope(SCOPE_DOCUMENTS_WRITE)
        }

        (&Method::POST, ["api", "v1", "documents", _, "publish"])
        | (&Method::POST, ["api", "v1", "documents", _, "unpublish"])
        | (&Method::PUT, ["api", "v1", "documents", _, "visibility"])
        | (&Method::PUT, ["api", "v1", "documents", _, "publication"])
        | (&Method::PUT, ["api", "v1", "documents", _, "readers", _])
        | (&Method::DELETE, ["api", "v1", "documents", _, "readers", _]) => {
            RequiredScope::Scope(SCOPE_DOCUMENTS_PUBLISH)
        }

        (
            &Method::POST,
            ["api", "v1", "media"]
            | ["api", "v1", "media", "generate"]
            | ["api", "v1", "media", "suggest-prompt"],
        ) => RequiredScope::Scope(SCOPE_MEDIA_WRITE),

        (&Method::POST, ["api", "v1", "public-documents", _, "comments"]) => {
            RequiredScope::Scope(SCOPE_COMMENTS_WRITE)
        }

        _ => RequiredScope::Denied,
    }
}

pub fn authorize(
    database: &Database,
    user_id: &str,
    method: &Method,
    path: &str,
    public_origin: &str,
) -> Result<(), ApiError> {
    let origin = normalized_origin(public_origin);
    match required_scope(method, path) {
        RequiredScope::Denied => Err(ApiError::forbidden(
            "Cybion thread tokens cannot access this endpoint",
        )),
        RequiredScope::Any => {
            if !database.has_any_cybion_thread_token_scope(user_id)? {
                return Err(ApiError::forbidden(format!(
                    "Cybion thread token access is not enabled for this user; configure allowed scopes at {origin}/settings/cybion"
                )));
            }
            Ok(())
        }
        RequiredScope::Scope(scope) => {
            if !database.has_cybion_thread_token_scope(user_id, scope)? {
                return Err(ApiError::forbidden(format!(
                    "Cybion thread token is missing required scope \"{scope}\"; enable it at {origin}/settings/cybion"
                )));
            }
            Ok(())
        }
    }
}

pub fn read_settings(
    database: &Database,
    user_id: &str,
    issuer: &str,
    public_origin: &str,
) -> Result<CybionThreadTokenSettings, ApiError> {
    let rows = database.list_cybion_thread_token_scopes(user_id)?;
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

#[must_use]
pub fn normalized_origin(public_origin: &str) -> &str {
    let trimmed = public_origin.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        DEFAULT_PUBLIC_ORIGIN
    } else {
        trimmed
    }
}

#[must_use]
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

#[cfg(test)]
mod tests {
    use ed25519_dalek::{Signer, SigningKey};
    use serde_json::json;

    use super::*;

    fn sign_token(signing_key: &SigningKey, kid: &str, claims: &Value) -> String {
        let header = URL_SAFE_NO_PAD.encode(
            serde_json::to_vec(&json!({
                "alg": "EdDSA",
                "typ": "JWT",
                "kid": kid,
            }))
            .unwrap(),
        );
        let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims).unwrap());
        let signing_input = format!("{header}.{payload}");
        let signature = signing_key.sign(signing_input.as_bytes());
        let sig_b64 = URL_SAFE_NO_PAD.encode(signature.to_bytes());
        format!("{signing_input}.{sig_b64}")
    }

    fn verifier_for(kid: &str, signing_key: &SigningKey) -> ThreadTokenVerifier {
        let mut keys = HashMap::new();
        keys.insert(kid.to_owned(), signing_key.verifying_key());
        ThreadTokenVerifier::pinned(keys)
    }

    #[tokio::test]
    async fn verifies_valid_token_and_rejects_expired_tampered_or_wrong_issuer() {
        let signing_key = SigningKey::from_bytes(&[7u8; 32]);
        let verifier = verifier_for("k1", &signing_key);
        let now = chrono::Utc::now().timestamp();

        let valid = sign_token(
            &signing_key,
            "k1",
            &json!({
                "iss": CYBION_ISSUER,
                "sub": "thread-1",
                "user_id": "user-1",
                "exp": now + 60,
                "nbf": now - 5,
            }),
        );
        assert!(verifier.looks_like_thread_token(&valid));
        let verified = verifier.verify(&valid).await.unwrap();
        assert_eq!(
            verified,
            VerifiedThreadToken {
                thread_id: "thread-1".to_owned(),
                user_id: "user-1".to_owned(),
            }
        );

        let expired = sign_token(
            &signing_key,
            "k1",
            &json!({
                "iss": CYBION_ISSUER,
                "sub": "thread-1",
                "user_id": "user-1",
                "exp": now - 1,
            }),
        );
        assert!(verifier.verify(&expired).await.is_err());

        let wrong_iss = sign_token(
            &signing_key,
            "k1",
            &json!({
                "iss": "https://auth.ntnl.io",
                "sub": "thread-1",
                "user_id": "user-1",
                "exp": now + 60,
            }),
        );
        assert!(!verifier.looks_like_thread_token(&wrong_iss));
        assert!(verifier.verify(&wrong_iss).await.is_err());

        let other_key = SigningKey::from_bytes(&[9u8; 32]);
        let bad_sig = sign_token(
            &other_key,
            "k1",
            &json!({
                "iss": CYBION_ISSUER,
                "sub": "thread-1",
                "user_id": "user-1",
                "exp": now + 60,
            }),
        );
        assert!(verifier.verify(&bad_sig).await.is_err());
    }

    #[test]
    fn parses_jwks_and_normalizes_scopes() {
        let signing_key = SigningKey::from_bytes(&[11u8; 32]);
        let x = URL_SAFE_NO_PAD.encode(signing_key.verifying_key().as_bytes());
        let doc = json!({
            "keys": [
                { "kty": "OKP", "crv": "Ed25519", "kid": "k1", "x": x },
                { "kty": "RSA", "kid": "ignored" },
            ]
        });
        let keys = parse_jwks(&doc);
        assert_eq!(keys.len(), 1);
        assert_eq!(keys.get("k1"), Some(&signing_key.verifying_key()));

        let normalized = normalize_scopes(vec![
            "comments:write".to_owned(),
            "documents:read".to_owned(),
            "documents:read".to_owned(),
        ])
        .unwrap();
        assert_eq!(normalized, vec!["documents:read", "comments:write"]);
        assert!(normalize_scopes(vec!["admin:all".to_owned()]).is_err());
    }

    #[test]
    fn maps_routes_to_expected_scopes_and_denies_control_plane() {
        assert_eq!(
            required_scope(&Method::GET, "/api/v1/me"),
            RequiredScope::Any
        );
        assert_eq!(
            required_scope(&Method::GET, "/api/v1/documents"),
            RequiredScope::Scope(SCOPE_DOCUMENTS_READ)
        );
        assert_eq!(
            required_scope(&Method::POST, "/api/v1/documents"),
            RequiredScope::Scope(SCOPE_DOCUMENTS_WRITE)
        );
        assert_eq!(
            required_scope(&Method::POST, "/api/v1/documents/d1/publish"),
            RequiredScope::Scope(SCOPE_DOCUMENTS_PUBLISH)
        );
        assert_eq!(
            required_scope(&Method::POST, "/api/v1/documents/d1/unpublish"),
            RequiredScope::Scope(SCOPE_DOCUMENTS_PUBLISH)
        );
        assert_eq!(
            required_scope(&Method::PUT, "/api/v1/documents/d1/visibility"),
            RequiredScope::Scope(SCOPE_DOCUMENTS_PUBLISH)
        );
        assert_eq!(
            required_scope(&Method::POST, "/api/v1/media"),
            RequiredScope::Scope(SCOPE_MEDIA_WRITE)
        );
        assert_eq!(
            required_scope(&Method::POST, "/api/v1/media/suggest-prompt"),
            RequiredScope::Scope(SCOPE_MEDIA_WRITE)
        );
        assert_eq!(
            required_scope(&Method::POST, "/api/v1/public-documents/d1/comments"),
            RequiredScope::Scope(SCOPE_COMMENTS_WRITE)
        );
        assert_eq!(
            required_scope(&Method::GET, "/api/v1/settings/cybion-thread-token"),
            RequiredScope::Denied
        );
        assert_eq!(
            required_scope(&Method::PUT, "/api/v1/settings/cybion-thread-token"),
            RequiredScope::Denied
        );
        assert_eq!(
            required_scope(&Method::GET, "/api/v1/api-keys"),
            RequiredScope::Denied
        );
        assert_eq!(
            required_scope(&Method::GET, "/api/v1/admin/overview"),
            RequiredScope::Denied
        );
    }

    #[test]
    fn authorizes_per_user_scopes_and_renders_agent_guide() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path()).unwrap();

        assert!(
            authorize(
                &db,
                "u1",
                &Method::GET,
                "/api/v1/me",
                "https://docs.ntnl.io"
            )
            .is_err()
        );

        db.save_cybion_thread_token_scopes("u1", &["documents:read".to_owned()])
            .unwrap();
        assert!(
            authorize(
                &db,
                "u1",
                &Method::GET,
                "/api/v1/me",
                "https://docs.ntnl.io"
            )
            .is_ok()
        );
        assert!(
            authorize(
                &db,
                "u1",
                &Method::GET,
                "/api/v1/documents",
                "https://docs.ntnl.io"
            )
            .is_ok()
        );
        assert!(
            authorize(
                &db,
                "u1",
                &Method::POST,
                "/api/v1/documents",
                "https://docs.ntnl.io"
            )
            .is_err()
        );
        assert!(
            authorize(
                &db,
                "u1",
                &Method::GET,
                "/api/v1/settings/cybion-thread-token",
                "https://docs.ntnl.io"
            )
            .is_err()
        );

        let settings = read_settings(&db, "u1", CYBION_ISSUER, "https://docs.ntnl.io").unwrap();
        assert_eq!(settings.scopes, vec!["documents:read"]);
        assert_eq!(
            settings.agent_guide_url,
            "https://docs.ntnl.io/.well-known/agent.md"
        );
        assert!(settings.updated_at.is_some());

        let guide = render_agent_guide("https://docs.ntnl.io", CYBION_ISSUER);
        assert!(guide.contains("https://docs.ntnl.io/settings/cybion"));
        assert!(guide.contains("documents:read"));
        assert!(guide.contains("create_thread_token"));
    }
}
