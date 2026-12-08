//! Auth Mini 令牌（Ed25519 JWKS）与 user API key 校验。
use std::cell::RefCell;
use std::collections::HashMap;

use base64::Engine;
use ed25519_dalek::{Signature, VerifyingKey};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use worker::*;

use crate::db::Db;
use crate::http::ApiError;

const JWKS_REFRESH_AFTER_SECONDS: i64 = 6 * 3600;
const JWKS_MAX_STALE_SECONDS: i64 = 24 * 3600;
const JWKS_UNKNOWN_KID_COOLDOWN_SECONDS: i64 = 30;
const CLOCK_TOLERANCE_SECONDS: i64 = 10;

#[derive(Clone, Debug)]
pub struct Principal {
    pub user_id: String,
    pub via_api_key: bool,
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

struct CachedJwks {
    issuer: String,
    fetched_at: i64,
    last_refresh_attempt_at: i64,
    keys: HashMap<String, VerifyingKey>,
}

thread_local! {
    static JWKS_CACHE: RefCell<Option<CachedJwks>> = const { RefCell::new(None) };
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

fn lookup_cached_key(issuer: &str, kid: &str, now: i64) -> CacheLookup {
    JWKS_CACHE.with(|cell| {
        let cache = cell.borrow();
        let Some(entry) = cache.as_ref().filter(|entry| entry.issuer == issuer) else {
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

fn mark_refresh_attempt(issuer: &str, now: i64) {
    JWKS_CACHE.with(|cell| {
        if let Some(entry) = cell.borrow_mut().as_mut().filter(|entry| entry.issuer == issuer) {
            entry.last_refresh_attempt_at = now;
        }
    });
}

fn store_jwks(issuer: &str, keys: HashMap<String, VerifyingKey>, now: i64) {
    JWKS_CACHE.with(|cell| {
        *cell.borrow_mut() = Some(CachedJwks {
            issuer: issuer.to_owned(),
            fetched_at: now,
            last_refresh_attempt_at: now,
            keys,
        });
    });
}

async fn fetch_jwks(issuer: &str) -> std::result::Result<HashMap<String, VerifyingKey>, ApiError> {
    let url = format!("{issuer}/jwks");
    let mut response = Fetch::Url(url.parse().map_err(|_| ApiError::Internal("bad jwks url".into()))?)
        .send()
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    if response.status_code() != 200 {
        return Err(ApiError::Internal(format!(
            "jwks fetch failed with status {}",
            response.status_code()
        )));
    }
    let set: JwkSet = response.json().await.map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(parse_jwk_set(set))
}

async fn verifying_key(issuer: &str, kid: &str) -> std::result::Result<VerifyingKey, ApiError> {
    let issuer = issuer.trim_end_matches('/');
    let now = crate::db::now();
    let stale_fallback = match lookup_cached_key(issuer, kid, now) {
        CacheLookup::Hit(key) => return Ok(key),
        CacheLookup::CooldownMiss => {
            return Err(ApiError::Unauthorized("invalid or expired bearer token".to_owned()));
        }
        CacheLookup::NeedsRefresh { stale_fallback } => stale_fallback,
    };

    mark_refresh_attempt(issuer, now);
    match fetch_jwks(issuer).await {
        Ok(keys) => {
            let found = keys.get(kid).copied();
            store_jwks(issuer, keys, crate::db::now());
            found.ok_or_else(|| ApiError::Unauthorized("invalid or expired bearer token".to_owned()))
        }
        Err(err) => stale_fallback.ok_or(err),
    }
}

pub async fn verify_token(token: &str, issuer: &str, audience: &str) -> std::result::Result<Principal, ApiError> {
    let invalid = || ApiError::Unauthorized("invalid or expired bearer token".to_owned());
    let mut parts = token.split('.');
    let (Some(header), Some(payload), Some(signature), None) =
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
    let header: Header = serde_json::from_slice(&decode(header).ok_or_else(invalid)?).map_err(|_| invalid())?;
    if !header.alg.is_empty() && header.alg != "EdDSA" {
        return Err(invalid());
    }
    let claims: Claims = serde_json::from_slice(&decode(payload).ok_or_else(invalid)?).map_err(|_| invalid())?;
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
    let key = verifying_key(issuer, &header.kid).await?;
    let sig_bytes = decode(signature).ok_or_else(invalid)?;
    let sig = Signature::from_slice(&sig_bytes).map_err(|_| invalid())?;
    let signing_input = format!("{header}.{payload}", header = token.split('.').next().unwrap_or_default());
    use ed25519_dalek::Verifier;
    key.verify(signing_input.as_bytes(), &sig).map_err(|_| invalid())?;
    Ok(Principal { user_id: claims.sub, via_api_key: false })
}

pub async fn principal(req: &Request, db: &Db, issuer: &str, audience: &str) -> std::result::Result<Principal, ApiError> {
    let token = req
        .headers()
        .get("authorization")
        .ok()
        .flatten()
        .and_then(|value| value.strip_prefix("Bearer ").map(str::to_owned))
        .filter(|token| !token.is_empty())
        .ok_or_else(|| ApiError::Unauthorized("invalid or expired bearer token".to_owned()))?;
    let Some(rest) = token.strip_prefix("ctx_") else {
        return verify_token(&token, issuer, audience).await;
    };
    let Some((user_id, secret)) = rest.split_once('_').filter(|(u, s)| !u.is_empty() && !s.is_empty()) else {
        return Err(ApiError::Unauthorized("invalid API key".to_owned()));
    };
    match db.authenticate_api_key(user_id, &hash_secret(secret)).await? {
        true => Ok(Principal { user_id: user_id.to_owned(), via_api_key: true }),
        false => Err(ApiError::Unauthorized("invalid API key".to_owned())),
    }
}

pub async fn optional_principal(req: &Request, db: &Db, issuer: &str, audience: &str) -> Option<Principal> {
    let has_auth = req
        .headers()
        .get("authorization")
        .ok()
        .flatten()
        .is_some_and(|v| v.starts_with("Bearer "));
    if !has_auth {
        return None;
    }
    principal(req, db, issuer, audience).await.ok()
}
