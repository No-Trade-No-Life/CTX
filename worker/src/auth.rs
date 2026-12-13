//! Auth Mini 令牌（Ed25519 JWKS）、Cybion Thread Token 与 user API key 校验。
use std::cell::RefCell;
use std::collections::HashMap;

use base64::Engine;
use ed25519_dalek::{Signature, VerifyingKey};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use worker::*;

use crate::db::Db;
use crate::http::ApiError;
use crate::thread_tokens::{
    looks_like_thread_token, CYBION_ISSUER, CYBION_JWKS_URL, SCOPE_DOCUMENTS_READ,
};

const JWKS_REFRESH_AFTER_SECONDS: i64 = 6 * 3600;
const JWKS_MAX_STALE_SECONDS: i64 = 24 * 3600;
const JWKS_UNKNOWN_KID_COOLDOWN_SECONDS: i64 = 30;
const CLOCK_TOLERANCE_SECONDS: i64 = 10;

#[derive(Clone, Debug)]
pub struct Principal {
    pub user_id: String,
    pub via_api_key: bool,
    pub via_thread_token: bool,
}

#[derive(Deserialize)]
struct Jwk {
    kid: String,
    x: String,
    #[serde(default)]
    kty: String,
    #[serde(default)]
    crv: String,
}

#[derive(Deserialize)]
struct JwkSet {
    keys: Vec<Jwk>,
}

#[derive(Deserialize)]
struct Claims {
    sub: String,
    #[serde(default)]
    aud: serde_json::Value,
    #[serde(default)]
    exp: Option<i64>,
    #[serde(default)]
    iss: Option<String>,
}

#[derive(Deserialize)]
struct ThreadTokenClaims {
    sub: String,
    user_id: String,
    iss: String,
    exp: i64,
    #[serde(default)]
    nbf: Option<i64>,
}

struct CachedJwks {
    fetched_at: i64,
    last_refresh_attempt_at: i64,
    keys: HashMap<String, VerifyingKey>,
}

thread_local! {
    static JWKS_CACHE: RefCell<HashMap<String, CachedJwks>> = RefCell::new(HashMap::new());
}

fn decode(segment: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(segment).ok()
}

pub fn hash_secret(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

fn audience_matches(aud: &serde_json::Value, expected: &str) -> bool {
    match aud {
        serde_json::Value::String(s) => s == expected,
        serde_json::Value::Array(items) => items.iter().any(|v| v.as_str() == Some(expected)),
        _ => false,
    }
}

fn is_expired(exp: i64, now: i64) -> bool {
    exp <= now - CLOCK_TOLERANCE_SECONDS
}

fn parse_jwk_set(set: JwkSet) -> HashMap<String, VerifyingKey> {
    let mut keys = HashMap::new();
    for jwk in set.keys {
        if (!jwk.kty.is_empty() && jwk.kty != "OKP") || (!jwk.crv.is_empty() && jwk.crv != "Ed25519") {
            continue;
        }
        let Some(bytes) = decode(&jwk.x) else {
            continue;
        };
        let Ok(array): std::result::Result<[u8; 32], _> = bytes.try_into() else {
            continue;
        };
        if let Ok(key) = VerifyingKey::from_bytes(&array) {
            keys.insert(jwk.kid, key);
        }
    }
    keys
}

enum CacheLookup {
    Hit(VerifyingKey),
    CooldownMiss,
    NeedsRefresh { stale_fallback: Option<VerifyingKey> },
}

fn lookup_cached_key(jwks_url: &str, kid: &str, now: i64) -> CacheLookup {
    JWKS_CACHE.with(|cell| {
        let cache = cell.borrow();
        let Some(entry) = cache.get(jwks_url) else {
            return CacheLookup::NeedsRefresh { stale_fallback: None };
        };
        let age = now.saturating_sub(entry.fetched_at);
        let key = entry.keys.get(kid).copied();
        if age < JWKS_REFRESH_AFTER_SECONDS {
            if let Some(key) = key {
                return CacheLookup::Hit(key);
            }
            if now.saturating_sub(entry.last_refresh_attempt_at) < JWKS_UNKNOWN_KID_COOLDOWN_SECONDS {
                return CacheLookup::CooldownMiss;
            }
        }
        let stale_fallback = if age < JWKS_MAX_STALE_SECONDS { key } else { None };
        if let Some(key) = stale_fallback {
            if now.saturating_sub(entry.last_refresh_attempt_at) < JWKS_UNKNOWN_KID_COOLDOWN_SECONDS {
                return CacheLookup::Hit(key);
            }
        }
        CacheLookup::NeedsRefresh { stale_fallback }
    })
}

fn mark_refresh_attempt(jwks_url: &str, now: i64) {
    JWKS_CACHE.with(|cell| {
        if let Some(entry) = cell.borrow_mut().get_mut(jwks_url) {
            entry.last_refresh_attempt_at = now;
        }
    });
}

fn store_jwks(jwks_url: &str, keys: HashMap<String, VerifyingKey>, now: i64) {
    JWKS_CACHE.with(|cell| {
        cell.borrow_mut().insert(
            jwks_url.to_owned(),
            CachedJwks {
                fetched_at: now,
                last_refresh_attempt_at: now,
                keys,
            },
        );
    });
}

async fn fetch_jwks(jwks_url: &str) -> std::result::Result<HashMap<String, VerifyingKey>, ApiError> {
    let mut response = Fetch::Url(
        jwks_url
            .parse()
            .map_err(|_| ApiError::Internal("bad jwks url".into()))?,
    )
    .send()
    .await
    .map_err(|e| ApiError::Unavailable(format!("JWKS is unavailable: {e}")))?;
    if response.status_code() != 200 {
        return Err(ApiError::Unavailable(format!(
            "JWKS fetch failed with status {}",
            response.status_code()
        )));
    }
    let set: JwkSet = response
        .json()
        .await
        .map_err(|e| ApiError::Unavailable(format!("JWKS parse failed: {e}")))?;
    Ok(parse_jwk_set(set))
}

async fn verifying_key(
    jwks_url: &str,
    kid: &str,
    unknown_key_message: &str,
) -> std::result::Result<VerifyingKey, ApiError> {
    let now = crate::db::now();
    let stale_fallback = match lookup_cached_key(jwks_url, kid, now) {
        CacheLookup::Hit(key) => return Ok(key),
        CacheLookup::CooldownMiss => {
            return Err(ApiError::Unauthorized(unknown_key_message.to_owned()));
        }
        CacheLookup::NeedsRefresh { stale_fallback } => stale_fallback,
    };

    mark_refresh_attempt(jwks_url, now);
    match fetch_jwks(jwks_url).await {
        Ok(keys) => {
            let found = keys.get(kid).copied();
            store_jwks(jwks_url, keys, crate::db::now());
            found.ok_or_else(|| ApiError::Unauthorized(unknown_key_message.to_owned()))
        }
        Err(err) => stale_fallback.ok_or(err),
    }
}

pub async fn verify_token(
    token: &str,
    issuer: &str,
    audience: &str,
) -> std::result::Result<Principal, ApiError> {
    let invalid = || ApiError::Unauthorized("invalid or expired bearer token".to_owned());
    let mut parts = token.split('.');
    let (Some(header_seg), Some(payload), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(invalid());
    };
    #[derive(Deserialize)]
    struct Header {
        kid: String,
        #[serde(default)]
        alg: String,
    }
    let header: Header =
        serde_json::from_slice(&decode(header_seg).ok_or_else(invalid)?).map_err(|_| invalid())?;
    if !header.alg.is_empty() && header.alg != "EdDSA" {
        return Err(invalid());
    }
    let claims: Claims =
        serde_json::from_slice(&decode(payload).ok_or_else(invalid)?).map_err(|_| invalid())?;
    if !audience_matches(&claims.aud, audience) {
        return Err(invalid());
    }
    if let Some(iss) = claims.iss.as_deref() {
        if iss.trim_end_matches('/') != issuer.trim_end_matches('/') {
            return Err(invalid());
        }
    }
    if let Some(exp) = claims.exp {
        if is_expired(exp, crate::db::now()) {
            return Err(invalid());
        }
    }
    let jwks_url = format!("{}/jwks", issuer.trim_end_matches('/'));
    let key = verifying_key(&jwks_url, &header.kid, "invalid or expired bearer token").await?;
    let sig_bytes = decode(signature).ok_or_else(invalid)?;
    let sig = Signature::from_slice(&sig_bytes).map_err(|_| invalid())?;
    let signing_input = format!("{header_seg}.{payload}");
    use ed25519_dalek::Verifier;
    key.verify(signing_input.as_bytes(), &sig)
        .map_err(|_| invalid())?;
    Ok(Principal {
        user_id: claims.sub,
        via_api_key: false,
        via_thread_token: false,
    })
}

pub async fn verify_thread_token(
    token: &str,
    issuer: &str,
    jwks_url: &str,
) -> std::result::Result<Principal, ApiError> {
    let mut parts = token.split('.');
    let (Some(header_seg), Some(payload), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(ApiError::Unauthorized(
            "invalid Cybion thread token format".to_owned(),
        ));
    };
    #[derive(Deserialize)]
    struct Header {
        #[serde(default)]
        kid: String,
        #[serde(default)]
        alg: String,
    }
    let header: Header = serde_json::from_slice(
        &decode(header_seg)
            .ok_or_else(|| ApiError::Unauthorized("invalid Cybion thread token encoding".to_owned()))?,
    )
    .map_err(|_| ApiError::Unauthorized("invalid Cybion thread token header".to_owned()))?;
    if header.alg != "EdDSA" {
        return Err(ApiError::Unauthorized(
            "unsupported Cybion thread token algorithm".to_owned(),
        ));
    }
    if header.kid.is_empty() {
        return Err(ApiError::Unauthorized(
            "Cybion thread token is missing kid".to_owned(),
        ));
    }
    let claims: ThreadTokenClaims = serde_json::from_slice(
        &decode(payload)
            .ok_or_else(|| ApiError::Unauthorized("invalid Cybion thread token encoding".to_owned()))?,
    )
    .map_err(|_| ApiError::Unauthorized("invalid Cybion thread token claims".to_owned()))?;
    let key = verifying_key(jwks_url, &header.kid, "unknown Cybion thread token signing key").await?;
    let sig_bytes = decode(signature)
        .ok_or_else(|| ApiError::Unauthorized("invalid Cybion thread token signature".to_owned()))?;
    let sig = Signature::from_slice(&sig_bytes)
        .map_err(|_| ApiError::Unauthorized("invalid Cybion thread token signature".to_owned()))?;
    let signing_input = format!("{header_seg}.{payload}");
    use ed25519_dalek::Verifier;
    key.verify(signing_input.as_bytes(), &sig)
        .map_err(|_| ApiError::Unauthorized("invalid Cybion thread token signature".to_owned()))?;

    if claims.iss.trim_end_matches('/') != issuer.trim_end_matches('/') {
        return Err(ApiError::Unauthorized(
            "invalid Cybion thread token issuer".to_owned(),
        ));
    }
    let now = crate::db::now();
    if claims.exp <= now {
        return Err(ApiError::Unauthorized(
            "Cybion thread token has expired; mint a fresh token with create_thread_token"
                .to_owned(),
        ));
    }
    if let Some(nbf) = claims.nbf {
        if nbf > now {
            return Err(ApiError::Unauthorized(
                "Cybion thread token is not valid yet".to_owned(),
            ));
        }
    }
    if claims.sub.is_empty() {
        return Err(ApiError::Unauthorized(
            "Cybion thread token is missing sub".to_owned(),
        ));
    }
    if claims.user_id.is_empty() {
        return Err(ApiError::Unauthorized(
            "Cybion thread token is missing user_id".to_owned(),
        ));
    }
    Ok(Principal {
        user_id: claims.user_id,
        via_api_key: false,
        via_thread_token: true,
    })
}

pub async fn principal(
    req: &Request,
    db: &Db,
    issuer: &str,
    audience: &str,
) -> std::result::Result<Principal, ApiError> {
    let token = req
        .headers()
        .get("authorization")
        .ok()
        .flatten()
        .and_then(|value| value.strip_prefix("Bearer ").map(str::to_owned))
        .filter(|token| !token.is_empty())
        .ok_or_else(|| ApiError::Unauthorized("invalid or expired bearer token".to_owned()))?;
    if let Some(rest) = token.strip_prefix("ctx_") {
        let Some((user_id, secret)) = rest
            .split_once('_')
            .filter(|(u, s)| !u.is_empty() && !s.is_empty())
        else {
            return Err(ApiError::Unauthorized("invalid API key".to_owned()));
        };
        return match db.authenticate_api_key(user_id, &hash_secret(secret)).await? {
            true => Ok(Principal {
                user_id: user_id.to_owned(),
                via_api_key: true,
                via_thread_token: false,
            }),
            false => Err(ApiError::Unauthorized("invalid API key".to_owned())),
        };
    }
    if looks_like_thread_token(&token, CYBION_ISSUER) {
        return verify_thread_token(&token, CYBION_ISSUER, CYBION_JWKS_URL).await;
    }
    verify_token(&token, issuer, audience).await
}

pub async fn optional_principal(
    req: &Request,
    db: &Db,
    issuer: &str,
    audience: &str,
) -> Option<Principal> {
    let has_auth = req
        .headers()
        .get("authorization")
        .ok()
        .flatten()
        .is_some_and(|v| v.starts_with("Bearer "));
    if !has_auth {
        return None;
    }
    let principal = principal(req, db, issuer, audience).await.ok()?;
    if principal.via_thread_token
        && !db
            .has_cybion_thread_token_scope(&principal.user_id, SCOPE_DOCUMENTS_READ)
            .await
            .unwrap_or(false)
    {
        return None;
    }
    Some(principal)
}
