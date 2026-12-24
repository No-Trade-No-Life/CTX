//! HTTP 层：与 axum 版逐条对齐的公开面（第一阶段）+ 媒体 + 接口性能指标。
use serde_json::json;
use worker::*;

use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::auth::{self, hash_secret, Principal};
use crate::db::{document_from_row, jstr, Db, DocRow};
use crate::models::{AiTaskModels, DocumentMove, DocumentSave, NewDocument, NewDocumentComment};

#[derive(Debug)]
pub enum ApiError {
    BadRequest(String),
    Forbidden(String),
    NotFound,
    Unauthorized(String),
    Unavailable(String),
    Internal(String),
}

impl ApiError {
    pub fn message(&self) -> String {
        match self {
            Self::BadRequest(m) => format!("bad request: {m}"),
            Self::Forbidden(m) => format!("forbidden: {m}"),
            Self::NotFound => "not found".to_owned(),
            Self::Unauthorized(m) => format!("unauthorized: {m}"),
            Self::Unavailable(m) => format!("unavailable: {m}"),
            Self::Internal(m) => format!("database error: {m}"),
        }
    }

    pub fn status(&self) -> u16 {
        match self {
            Self::BadRequest(_) => 400,
            Self::Forbidden(_) => 403,
            Self::NotFound => 404,
            Self::Unauthorized(_) => 401,
            Self::Unavailable(_) => 503,
            Self::Internal(_) => 502,
        }
    }
}

impl From<worker::Error> for ApiError {
    fn from(error: worker::Error) -> Self {
        Self::Internal(error.to_string())
    }
}

type ApiResult = std::result::Result<Response, ApiError>;

fn error_response(error: ApiError) -> Response {
    let body = json!({ "error": error.message() }).to_string();
    Response::from_json(&json!({ "error": error.message() }))
        .or_else(|_| Response::ok(body))
        .unwrap_or_else(|_| Response::empty().unwrap())
        .with_status(error.status())
}

pub fn json<T: serde::Serialize>(value: &T) -> ApiResult {
    Ok(Response::from_json(value)?)
}

fn query_param(url: &Url, key: &str) -> Option<String> {
    url.query_pairs().find(|(k, _)| k == key).map(|(_, v)| v.to_string())
}

pub fn normalize_route(path: &str) -> String {
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let mut out = String::new();
    for (index, segment) in segments.iter().enumerate() {
        out.push('/');
        let stem = segment.strip_suffix(".md").or_else(|| segment.strip_suffix(".png")).unwrap_or(segment);
        let dynamic = stem.len() >= 16
            && stem.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
        if dynamic {
            out.push(':');
            out.push_str(segments[index.saturating_sub(1)].trim_end_matches('s'));
            out.push_str("_id");
        } else {
            out.push_str(segment);
        }
    }
    if out.is_empty() {
        out.push('/');
    }
    out
}

fn is_media_id(value: &str) -> bool {
    value.len() == 64 && value.chars().all(|c| c.is_ascii_hexdigit())
}

fn image_content_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF8") {
        Some("image/gif")
    } else if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

pub async fn route(mut req: Request, env: Env, ctx: &Context) -> Result<Response> {
    let url = req.url()?;
    let path = url.path().to_owned();
    let method = req.method().to_string();

    let result = dispatch(&mut req, &env, ctx, &path, &method, &url).await;
    let response = match result {
        Ok(response) => response,
        Err(error) => error_response(error),
    };
    Ok(response)
}

async fn dispatch(req: &mut Request, env: &Env, ctx: &Context, path: &str, method: &str, url: &Url) -> ApiResult {
    let db = Db::new(env)?;
    if path == "/api/health" {
        return json(&json!({ "status": "ok", "service": "ctx" }));
    }
    if let Some(media_id) = path.strip_prefix("/media/") {
        return media(env, media_id).await;
    }
    if let Some(rest) = path.strip_prefix("/api/public/documents/") {
        if let Some(document_id) = rest.strip_suffix("/comments") {
            let language = query_param(url, "language")
                .ok_or_else(|| ApiError::BadRequest("language is required".to_owned()))?;
            return json(&db.public_comments(document_id, &language).await?);
        }
        if !rest.contains('/') {
            let language = query_param(url, "language");
            let (issuer, audience) = auth_config(env);
            let viewer = auth::optional_principal(req, &db, &issuer, &audience).await;
            let mut document = match db
                .read_document(rest, language.as_deref(), viewer.as_ref().map(|p| p.user_id.as_str()))
                .await?
            {
                None => return Err(ApiError::NotFound),
                Some(Err(())) => return Err(ApiError::Forbidden("document is private".to_owned())),
                Some(Ok(document)) => document,
            };
            if document.is_translation_fallback && document.translation_status.is_none() {
                if let Some(target_lang) = language.as_deref() {
                    if let Some(request_id) = db.start_translation_for_document(rest, target_lang).await? {
                        document.translation_status = Some("running".to_owned());
                        let bg_env = env.clone();
                        ctx.wait_until(async move {
                            crate::execute_ai_request(bg_env, request_id).await;
                        });
                    }
                }
            }
            db.record_view(rest).await?;
            return json(&document);
        }
    }
    if let Some(rest) = path.strip_prefix("/api/public/users/") {
        if let Some(owner_id) = rest.strip_suffix("/profile") {
            let language = query_param(url, "language");
            let mut profile = db.public_user_profile(owner_id, language.as_deref()).await?;
            if let (Some(doc), Some(target_lang)) = (profile.profile.as_mut(), language.as_deref()) {
                if doc.is_translation_fallback && doc.translation_status.is_none() {
                    if let Some(request_id) = db.start_translation_for_document(&doc.id, target_lang).await? {
                        doc.translation_status = Some("running".to_owned());
                        let bg_env = env.clone();
                        ctx.wait_until(async move {
                            crate::execute_ai_request(bg_env, request_id).await;
                        });
                    }
                }
            }
            return json(&profile);
        }
    }
    if let Some(rest) = path.strip_prefix("/api/v1/") {
        return private(req, env, ctx, &db, rest, method, url).await;
    }
    Err(ApiError::NotFound)
}

async fn media(env: &Env, media_id: &str) -> ApiResult {
    if !is_media_id(media_id) {
        return Err(ApiError::NotFound);
    }
    let bucket = env.bucket("MEDIA")?;
    let Some(object) = bucket.get(media_id).execute().await? else {
        return Err(ApiError::NotFound);
    };
    let Some(body) = object.body() else {
        return Err(ApiError::NotFound);
    };
    let bytes = body.bytes().await?;
    let content_type = image_content_type(&bytes).ok_or(ApiError::NotFound)?;
    let headers = Headers::new();
    headers.set("content-type", content_type)?;
    headers.set("cache-control", "public, max-age=31536000, immutable")?;
    headers.set("x-content-type-options", "nosniff")?;
    let mut response = Response::from_bytes(bytes)?.with_headers(headers);
    response = response.with_status(200);
    Ok(response)
}

pub async fn assets(req: Request, env: &Env) -> Result<Response> {
    match env.assets("ASSETS") {
        Ok(assets) => assets.fetch_request(req).await,
        Err(_) => Response::error("not found", 404),
    }
}

pub fn media_prefix() -> &'static str {
    "media"
}

pub fn empty_ok() -> ApiResult {
    Ok(Response::empty()?.with_status(204))
}

pub fn no_content() -> Response {
    Response::empty().unwrap_or_else(|_| Response::ok("").unwrap())
}

pub fn _unused(value: &str) -> String {
    jstr(value).as_string().unwrap_or_default()
}

#[derive(Deserialize)]
struct DocumentInput {
    title: String,
    source_language: Option<String>,
    content: Option<String>,
    parent_id: Option<String>,
}

#[derive(Deserialize)]
struct DocumentUpdateInput {
    title: String,
    source_language: Option<String>,
    content: String,
    message: Option<String>,
    metadata: Option<Value>,
    #[serde(default)]
    autosave: bool,
}

#[derive(Deserialize)]
struct MoveInput {
    parent_id: Option<String>,
    after_id: Option<String>,
}

#[derive(Deserialize)]
struct AiTaskInput {
    task: String,
    #[serde(default)]
    target_language: Option<String>,
}

#[derive(Deserialize)]
struct AiConfigInput {
    #[serde(default)]
    model: String,
    #[serde(default)]
    image_model: String,
    #[serde(default)]
    task_models: AiTaskModels,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    clear_api_key: bool,
}

#[derive(Deserialize)]
struct GenerateImageInput {
    prompt: String,
    #[serde(default)]
    size: Option<String>,
    #[serde(default)]
    quality: Option<String>,
}

#[derive(Deserialize)]
struct SuggestImagePromptInput {
    #[serde(default)]
    title: String,
    #[serde(default)]
    before: String,
    #[serde(default)]
    after: String,
}

#[derive(Deserialize)]
struct PublishInput {
    visibility: String,
}

#[derive(Deserialize)]
struct PublicationTimeInput {
    published_at: i64,
}

#[derive(Deserialize)]
struct CommentAnchorInput {
    quote: String,
    prefix: String,
    suffix: String,
}

#[derive(Deserialize)]
struct CommentInput {
    language: String,
    content: String,
    anchor: Option<CommentAnchorInput>,
}

#[derive(Deserialize)]
struct ApiKeyInput {
    label: String,
}

#[derive(Deserialize)]
struct CybionScopesInput {
    scopes: Vec<String>,
}

fn language_or_und(value: Option<&str>) -> String {
    value.unwrap_or("und").to_owned()
}

fn publication_visibility(value: &str) -> std::result::Result<&'static str, ApiError> {
    match value {
        "public" => Ok("public"),
        "private" => Ok("private"),
        _ => Err(ApiError::BadRequest("visibility must be public or private".to_owned())),
    }
}

async fn require_root(db: &Db, principal: &Principal) -> std::result::Result<(), ApiError> {
    let root: Option<String> = db.root_user_id().await?;
    if root.as_deref() != Some(principal.user_id.as_str()) {
        return Err(ApiError::Forbidden("root administrator only".to_owned()));
    }
    Ok(())
}

async fn owned(db: &Db, principal: &Principal, document_id: &str) -> std::result::Result<(), ApiError> {
    match db.get_document(document_id).await? {
        Some(detail) if detail.document.owner_id == principal.user_id => Ok(()),
        _ => Err(ApiError::NotFound),
    }
}

fn auth_config(env: &Env) -> (String, String) {
    let issuer = env.var("AUTH_ISSUER").map(|v| v.to_string()).unwrap_or_else(|_| "https://auth.ntnl.io".to_owned());
    let audience = env.var("AUTH_AUDIENCE").map(|v| v.to_string()).unwrap_or_else(|_| "ctx.ntnl.io".to_owned());
    (issuer, audience)
}

fn configured_site_origin(env: &Env) -> String {
    env.var("SITE_ORIGIN")
        .map(|v| v.to_string())
        .unwrap_or_else(|_| crate::thread_tokens::DEFAULT_PUBLIC_ORIGIN.to_owned())
}

async fn private(req: &mut Request, env: &Env, ctx: &Context, db: &Db, rest: &str, method: &str, _url: &Url) -> ApiResult {
    let (issuer, audience) = auth_config(env);
    let public_origin = configured_site_origin(env);
    let principal = auth::principal(req, db, &issuer, &audience).await?;
    if principal.via_thread_token {
        crate::thread_tokens::authorize(db, &principal.user_id, method, rest, &public_origin).await?;
    }

    if rest == "me" && method == "GET" {
        let root: Option<String> = db.root_user_id().await?;
        return json(&json!({
            "user_id": principal.user_id,
            "is_root": root.as_deref() == Some(principal.user_id.as_str()),
            "setup_required": root.is_none(),
        }));
    }
    if rest == "setup" && method == "POST" {
        let root: Option<String> = db.root_user_id().await?;
        if let Some(root) = root {
            if root != principal.user_id {
                return Err(ApiError::Forbidden("root user has already been initialized".to_owned()));
            }
        } else {
            db.initialize_root_user(&principal.user_id).await?;
        }
        return json(&json!({ "user_id": principal.user_id, "is_root": true, "setup_required": false }));
    }
    if rest == "api-keys" {
        if method == "GET" {
            return json(&db.list_api_keys(&principal.user_id).await?);
        }
        if method == "POST" {
            let input: ApiKeyInput = req.json().await?;
            let secret = uuid::Uuid::new_v4().simple().to_string();
            let prefix: String = secret.chars().take(10).collect();
            let key = db.create_api_key(&principal.user_id, &input.label, &prefix, &hash_secret(&secret)).await?;
            let mut value = serde_json::to_value(&key).unwrap_or_else(|_| json!({}));
            if let Value::Object(map) = &mut value {
                map.insert("secret".to_owned(), Value::String(format!("ctx_{}_{}", principal.user_id, secret)));
            }
            let response = Response::from_json(&value)?;
            return Ok(response.with_status(201));
        }
    }
    if let Some(id) = rest.strip_prefix("api-keys/") {
        if method == "DELETE" {
            if db.revoke_api_key(&principal.user_id, id).await? {
                return empty_ok();
            }
            return Err(ApiError::NotFound);
        }
    }
    if rest == "settings/ai" {
        if principal.via_api_key || principal.via_thread_token {
            return Err(ApiError::Forbidden(
                "AI settings require a signed-in user session".to_owned(),
            ));
        }
        if method == "GET" {
            return json(&db.user_ai_configuration(&principal.user_id).await?);
        }
        if method == "PUT" {
            let input: AiConfigInput = req.json().await?;
            let configuration = db
                .save_user_ai_config(
                    &principal.user_id,
                    &input.model,
                    &input.image_model,
                    &input.task_models,
                    input.api_key.as_deref(),
                    input.clear_api_key,
                )
                .await?;
            return json(&configuration);
        }
        return Err(ApiError::NotFound);
    }
    if rest == "settings/ai/models" && method == "GET" {
        if principal.via_api_key || principal.via_thread_token {
            return Err(ApiError::Forbidden(
                "AI settings require a signed-in user session".to_owned(),
            ));
        }
        let api_key = db.user_ai_api_key(&principal.user_id).await?;
        let models = crate::ai::fetch_norm_models(api_key.as_deref())
            .await
            .map_err(ApiError::Unavailable)?;
        return json(&models);
    }
    if rest == "settings/ai/test" && method == "POST" {
        if principal.via_api_key || principal.via_thread_token {
            return Err(ApiError::Forbidden(
                "AI settings require a signed-in user session".to_owned(),
            ));
        }
        let input: AiConfigInput = req.json().await?;
        let api_key = match input
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            Some(key) => key.to_owned(),
            None => db.user_ai_api_key(&principal.user_id).await?.ok_or_else(|| {
                ApiError::BadRequest("Norm API token is required to test AI configuration".to_owned())
            })?,
        };
        let config = crate::ai::AiConfig {
            model: crate::ai::effective_text_model(&input.model),
            image_model: crate::ai::effective_image_model(&input.image_model),
            task_models: input.task_models.normalized(),
            api_key,
        };
        let request_id = crate::ai::test_config(&config)
            .await
            .map_err(ApiError::Unavailable)?;
        return json(&json!({ "request_id": request_id }));
    }
    if rest == "settings/cybion-thread-token" {
        if principal.via_api_key || principal.via_thread_token {
            return Err(ApiError::Forbidden(
                "Cybion thread token settings require a signed-in user session".to_owned(),
            ));
        }
        if method == "GET" {
            let settings = crate::thread_tokens::read_settings(
                db,
                &principal.user_id,
                crate::thread_tokens::CYBION_ISSUER,
                &public_origin,
            )
            .await?;
            return json(&settings);
        }
        if method == "PUT" {
            let input: CybionScopesInput = req.json().await?;
            let scopes = crate::thread_tokens::normalize_scopes(input.scopes)?;
            db.save_cybion_thread_token_scopes(&principal.user_id, &scopes)
                .await?;
            let settings = crate::thread_tokens::read_settings(
                db,
                &principal.user_id,
                crate::thread_tokens::CYBION_ISSUER,
                &public_origin,
            )
            .await?;
            return json(&settings);
        }
        return Err(ApiError::NotFound);
    }
    if rest == "documents" {
        if method == "GET" {
            return json(&db.list_documents(&principal.user_id).await?);
        }
        if method == "POST" {
            let input: DocumentInput = req.json().await?;
            let created = db
                .create_document(&NewDocument {
                    title: &input.title,
                    content: input.content.as_deref().unwrap_or_default(),
                    message: "Created document",
                    author_id: &principal.user_id,
                    source_language: &language_or_und(input.source_language.as_deref()),
                    parent_id: input.parent_id.as_deref(),
                })
                .await?;
            return match created {
                Some(detail) => Ok(Response::from_json(&detail)?.with_status(201)),
                None => Err(ApiError::NotFound),
            };
        }
    }
    if rest == "profile-document" && method == "POST" {
        let detail = db.profile_document(&principal.user_id).await?;
        return Ok(Response::from_json(&detail)?.with_status(201));
    }
    if rest == "media" && method == "POST" {
        let bytes = req.bytes().await?;
        let content_type = image_content_type(&bytes)
            .ok_or_else(|| ApiError::BadRequest("only PNG, JPEG, GIF, and WebP images are supported".to_owned()))?;
        let media_id = format!("{:x}", Sha256::digest(&bytes));
        store_media(env, &media_id, &bytes, content_type).await?;
        let base = env.var("MEDIA_BASE_URL").map(|v| v.to_string()).unwrap_or_else(|_| "https://docs.ntnl.io/media".to_owned());
        return Ok(Response::from_json(&json!({ "id": media_id, "url": format!("{base}/{media_id}") }))?.with_status(201));
    }
    if rest == "media/generate" && method == "POST" {
        let input: GenerateImageInput = req.json().await?;
        let prompt = crate::ai::normalize_image_prompt(&input.prompt)
            .map_err(ApiError::BadRequest)?;
        let size = crate::ai::normalize_image_size(input.size.as_deref())
            .map_err(ApiError::BadRequest)?;
        let quality = crate::ai::normalize_image_quality(input.quality.as_deref())
            .map_err(ApiError::BadRequest)?;
        let config = db
            .user_ai_config(&principal.user_id)
            .await?
            .ok_or_else(|| {
                ApiError::Unavailable(
                    "Norm API token is not configured in your AI settings".to_owned(),
                )
            })?;
        let generated = crate::ai::generate_image(&config, &prompt, size, quality)
            .await
            .map_err(ApiError::Unavailable)?;
        const MAX_GENERATED_IMAGE_BYTES: usize = 16 * 1024 * 1024;
        if generated.bytes.len() > MAX_GENERATED_IMAGE_BYTES {
            return Err(ApiError::Unavailable("generated image exceeds 16 MiB limit".to_owned()));
        }
        let content_type = image_content_type(&generated.bytes).ok_or_else(|| {
            ApiError::Unavailable("generated image is not a supported PNG, JPEG, GIF, or WebP".to_owned())
        })?;
        let media_id = format!("{:x}", Sha256::digest(&generated.bytes));
        store_media(env, &media_id, &generated.bytes, content_type).await?;
        let base = env
            .var("MEDIA_BASE_URL")
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "https://docs.ntnl.io/media".to_owned());
        return Ok(Response::from_json(&json!({
            "id": media_id,
            "url": format!("{base}/{media_id}"),
            "revised_prompt": generated.revised_prompt,
            "model": generated.model,
        }))?
        .with_status(201));
    }
    if rest == "media/suggest-prompt" && method == "POST" {
        let input: SuggestImagePromptInput = req.json().await?;
        let context = crate::ai::build_image_prompt_context(&input.title, &input.before, &input.after)
            .map_err(ApiError::BadRequest)?;
        let config = db
            .user_ai_config(&principal.user_id)
            .await?
            .ok_or_else(|| {
                ApiError::Unavailable(
                    "Norm API token is not configured in your AI settings".to_owned(),
                )
            })?;
        let suggested = crate::ai::suggest_image_prompt(&config, &context)
            .await
            .map_err(ApiError::Unavailable)?;
        return json(&suggested);
    }
    if let Some(tail) = rest.strip_prefix("public-documents/") {
        if let Some(document_id) = tail.strip_suffix("/comments") {
            if method == "POST" {
                let input: CommentInput = req.json().await?;
                let anchor = input.anchor;
                let comment = db
                    .create_public_comment(&NewDocumentComment {
                        document_id,
                        author_id: &principal.user_id,
                        language: &input.language,
                        content: &input.content,
                        quote: anchor.as_ref().map(|a| a.quote.as_str()),
                        prefix: anchor.as_ref().map(|a| a.prefix.as_str()),
                        suffix: anchor.as_ref().map(|a| a.suffix.as_str()),
                    })
                    .await?;
                return match comment {
                    Some(comment) => Ok(Response::from_json(&comment)?.with_status(201)),
                    None => Err(ApiError::NotFound),
                };
            }
        }
    }
    if let Some(tail) = rest.strip_prefix("documents/") {
        let mut segments = tail.split('/');
        let document_id = segments.next().unwrap_or_default().to_owned();
        let action = segments.next();
        let extra = segments.next();
        let _ = &principal;
        match (action, method) {
            (None, "GET") => {
                owned(db, &principal, &document_id).await?;
                return match db.get_document(&document_id).await? {
                    Some(detail) => json(&detail),
                    None => Err(ApiError::NotFound),
                };
            }
            (None, "PUT") => {
                owned(db, &principal, &document_id).await?;
                let input: DocumentUpdateInput = req.json().await?;
                let title = input.title.trim();
                if title.is_empty() {
                    return Err(ApiError::BadRequest("document title is required".to_owned()));
                }
                let existing = db.get_document(&document_id).await?.ok_or(ApiError::NotFound)?;
                let metadata = input.metadata.unwrap_or_else(|| existing.document.metadata.clone());
                let source_language = match input.source_language.as_deref() {
                    Some(value) => language_or_und(Some(value)),
                    None => existing.document.source_language.clone(),
                };
                let default_message = if input.autosave {
                    crate::models::AUTOSAVE_REVISION_MESSAGE
                } else {
                    "Saved document"
                };
                let detail = db
                    .save_document(&DocumentSave {
                        id: &document_id,
                        title,
                        content: &input.content,
                        message: input.message.as_deref().unwrap_or(default_message),
                        author_id: &principal.user_id,
                        source_language: &source_language,
                        metadata: &metadata,
                        autosave: input.autosave,
                    })
                    .await?;
                return match detail {
                    Some(detail) => json(&detail),
                    None => Err(ApiError::NotFound),
                };
            }
            (None, "DELETE") => {
                owned(db, &principal, &document_id).await?;
                if db.delete_document(&document_id).await? {
                    return empty_ok();
                }
                return Err(ApiError::NotFound);
            }
            (Some("move"), "POST") => {
                owned(db, &principal, &document_id).await?;
                let input: MoveInput = req.json().await?;
                let outcome = db
                    .move_document(&DocumentMove { id: &document_id, parent_id: input.parent_id.as_deref(), after_id: input.after_id.as_deref() })
                    .await?;
                return match outcome {
                    crate::models::MoveDocumentOutcome::Moved(detail) => json(&detail),
                    crate::models::MoveDocumentOutcome::Missing => Err(ApiError::NotFound),
                    crate::models::MoveDocumentOutcome::InvalidTarget => Err(ApiError::BadRequest("invalid move target".to_owned())),
                };
            }
            (Some("publish"), "POST") => {
                owned(db, &principal, &document_id).await?;
                let input: PublishInput = req.json().await?;
                let visibility = publication_visibility(&input.visibility)?;
                return match db.publish_document(&document_id, visibility).await? {
                    Some((document, started_request)) => {
                        if let Some(request_id) = started_request {
                            let bg_env = env.clone();
                            ctx.wait_until(async move {
                                crate::execute_ai_request(bg_env, request_id).await;
                            });
                        }
                        json(&document)
                    }
                    None => Err(ApiError::NotFound),
                };
            }
            (Some("unpublish"), "POST") => {
                owned(db, &principal, &document_id).await?;
                return match db.unpublish_document(&document_id).await? {
                    Some(document) => json(&document),
                    None => Err(ApiError::NotFound),
                };
            }
            (Some("visibility"), "PUT") => {
                owned(db, &principal, &document_id).await?;
                let input: PublishInput = req.json().await?;
                let visibility = publication_visibility(&input.visibility)?;
                let existing = db.get_document(&document_id).await?.ok_or(ApiError::NotFound)?;
                if existing.document.status != "published" {
                    return Err(ApiError::BadRequest(
                        "document must be published before changing visibility".to_owned(),
                    ));
                }
                return match db.set_document_visibility(&document_id, visibility).await? {
                    Some(document) => json(&document),
                    None => Err(ApiError::BadRequest("document must be published before changing visibility".to_owned())),
                };
            }
            (Some("publication"), "GET") => {
                owned(db, &principal, &document_id).await?;
                return match db.publication_time(&document_id).await? {
                    Some(value) => json(&json!({ "published_at": value })),
                    None => Err(ApiError::NotFound),
                };
            }
            (Some("publication"), "PUT") => {
                owned(db, &principal, &document_id).await?;
                let input: PublicationTimeInput = req.json().await?;
                return match db.update_publication_time(&document_id, input.published_at).await? {
                    Some(value) => json(&json!({ "published_at": value })),
                    None => Err(ApiError::NotFound),
                };
            }
            (Some("readers"), "GET") => {
                owned(db, &principal, &document_id).await?;
                return json(&db.document_readers(&document_id).await?);
            }
            (Some("readers"), "PUT") => {
                owned(db, &principal, &document_id).await?;
                let user_id = extra.ok_or(ApiError::NotFound)?;
                db.grant_document_reader(&document_id, user_id).await?;
                return empty_ok();
            }
            (Some("readers"), "DELETE") => {
                owned(db, &principal, &document_id).await?;
                let user_id = extra.ok_or(ApiError::NotFound)?;
                db.revoke_document_reader(&document_id, user_id).await?;
                return empty_ok();
            }
            (Some("ai"), "POST") => {
                owned(db, &principal, &document_id).await?;
                let input: AiTaskInput = req.json().await?;
                let _ = input.target_language;
                let task = crate::ai::AiTask::parse(&input.task).ok_or_else(|| {
                    ApiError::BadRequest(format!("unsupported AI task: {}", input.task))
                })?;
                let detail = db
                    .get_document(&document_id)
                    .await?
                    .ok_or(ApiError::NotFound)?;
                let config = db.user_ai_config(&principal.user_id).await?.ok_or_else(|| {
                    ApiError::Unavailable(
                        "Norm API token is not configured in your AI settings".to_owned(),
                    )
                })?;
                let output = crate::ai::run_document_task(&config, &detail, task)
                    .await
                    .map_err(ApiError::Unavailable)?;
                let run = db
                    .record_ai_run(
                        &detail.document.id,
                        &detail.revision.id,
                        task.as_str(),
                        &output.output,
                        output.proposed_content.as_deref(),
                    )
                    .await?;
                return json(&run);
            }
            _ => {}
        }
    }
    if rest == "admin/performance" && method == "GET" {
        require_root(db, &principal).await?;
        return json(&db.route_performance().await?);
    }
    if rest == "admin/ai/requests" && method == "GET" {
        require_root(db, &principal).await?;
        return json(&db.list_ai_requests().await?);
    }
    if let Some(tail) = rest.strip_prefix("admin/ai/requests/") {
        if let Some(request_id) = tail.strip_suffix("/retry") {
            if method == "POST" && !request_id.contains('/') {
                require_root(db, &principal).await?;
                if !db.start_retry_ai_request(request_id).await? {
                    return Err(ApiError::NotFound);
                }
                let bg_env = env.clone();
                let owned_request_id = request_id.to_owned();
                ctx.wait_until(async move {
                    crate::execute_ai_request(bg_env, owned_request_id).await;
                });
                return json(&json!({ "status": "running", "id": request_id }));
            }
        }
    }
    if rest.starts_with("admin/") {
        return Err(ApiError::Unavailable("admin 接口迁移中，尚未在此版本启用".to_owned()));
    }
    Err(ApiError::NotFound)
}

async fn store_media(env: &Env, media_id: &str, bytes: &[u8], content_type: &str) -> std::result::Result<(), ApiError> {
    let bucket = env.bucket("MEDIA")?;
    let mut object = bucket.put(media_id, bytes.to_vec());
    object = object.http_metadata(HttpMetadata {
        content_type: Some(content_type.to_owned()),
        ..Default::default()
    });
    object.execute().await?;
    Ok(())
}

fn unused_doc_row(_row: DocRow) {}


pub fn is_static_asset_path(path: &str) -> bool {
    path.starts_with("/assets/")
        || path == "/docs-mark.svg"
        || path == "/og-default.png"
        || path == "/favicon.ico"
}

fn site_context(req: &Request, env: &Env, url: &Url) -> crate::seo::SiteContext {
    let canonical = env
        .var("SITE_ORIGIN")
        .map(|v| v.to_string())
        .unwrap_or_else(|_| crate::seo::DEFAULT_SITE_ORIGIN.to_owned());
    let req_host = url
        .host_str()
        .map(str::to_owned)
        .or_else(|| req.headers().get("host").ok().flatten())
        .unwrap_or_default();
    crate::seo::SiteContext::from_request(&canonical, &req_host)
}

fn lang_param(url: &Url) -> Option<String> {
    query_param(url, "lang")
        .or_else(|| query_param(url, "language"))
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty() && v.len() <= 24)
}

fn text_response(
    body: String,
    status: u16,
    content_type: &str,
    cache_control: &str,
    x_robots: Option<&str>,
    extra_headers: &[(&str, &str)],
    head_only: bool,
) -> Result<Response> {
    let headers = Headers::new();
    headers.set("content-type", content_type)?;
    headers.set("cache-control", cache_control)?;
    headers.set("x-content-type-options", "nosniff")?;
    if let Some(robots) = x_robots {
        headers.set("x-robots-tag", robots)?;
    }
    for (k, v) in extra_headers {
        headers.set(k, v)?;
    }
    let resp = if head_only {
        Response::empty()?
    } else {
        Response::ok(body)?
    };
    Ok(resp.with_status(status).with_headers(headers))
}

async fn load_html_template(env: &Env) -> Result<String> {
    let assets = env.assets("ASSETS")?;
    let template_req = Request::new("https://assets.local/index.html", Method::Get)?;
    let mut resp = assets.fetch_request(template_req).await?;
    resp.text().await
}

fn render_html_response(
    template: &str,
    ctx: &crate::seo::SiteContext,
    page: &crate::seo::RenderedPage,
    cache_control: &str,
    extra_headers: &[(&str, &str)],
    head_only: bool,
) -> Result<Response> {
    let html = crate::seo::inject_html_shell(template, ctx, page);
    text_response(
        html,
        page.status,
        "text/html; charset=utf-8",
        cache_control,
        ctx.x_robots_tag(page.indexable),
        extra_headers,
        head_only,
    )
}

fn is_private_app_path(path: &str) -> bool {
    path == "/documents"
        || path.starts_with("/documents/")
        || path == "/admin"
        || path.starts_with("/admin/")
        || path == "/settings"
        || path.starts_with("/settings/")
}

pub async fn public_web_or_seo(req: Request, env: Env) -> Result<Response> {
    let url = req.url()?;
    let path = url.path().to_owned();
    let method = req.method();
    if method != Method::Get && method != Method::Head {
        return assets(req, &env).await;
    }
    let head_only = method == Method::Head;
    let ctx = site_context(&req, &env, &url);
    let accept = req.headers().get("accept").ok().flatten();
    let wants_markdown = crate::seo::prefers_markdown(accept.as_deref());
    let lang = lang_param(&url);

    // -1. Well-Known Agent API guide: /.well-known/agent.md (unknown /.well-known/* -> 404)
    if path == "/.well-known/agent.md" {
        let origin = configured_site_origin(&env);
        let body = crate::thread_tokens::render_agent_guide(
            &origin,
            crate::thread_tokens::CYBION_ISSUER,
        );
        return text_response(
            body,
            200,
            "text/markdown; charset=utf-8",
            "public, max-age=300, s-maxage=300",
            None,
            &[],
            head_only,
        );
    }
    if path.starts_with("/.well-known/") {
        return text_response(
            "not found".to_owned(),
            404,
            "text/plain; charset=utf-8",
            "no-store",
            Some("noindex, nofollow"),
            &[],
            head_only,
        );
    }

    // 0. Dynamic OG social card PNGs: /og/p/{id}.png and /og/u/{owner_id}.png
    if let Some(rest) = path.strip_prefix("/og/p/") {
        if let Some(doc_id) = rest.strip_suffix(".png") {
            if !doc_id.is_empty() && !doc_id.contains('/') {
                return crate::og::serve_article_og(&env, &ctx, doc_id, lang.as_deref(), head_only).await;
            }
        }
    }
    if let Some(rest) = path.strip_prefix("/og/u/") {
        if let Some(owner_id) = rest.strip_suffix(".png") {
            if !owner_id.is_empty() && !owner_id.contains('/') {
                return crate::og::serve_author_og(&env, &ctx, owner_id, lang.as_deref(), head_only).await;
            }
        }
    }

    // 1. /robots.txt
    if path == "/robots.txt" {
        return text_response(
            crate::seo::render_robots_txt(&ctx),
            200,
            "text/plain; charset=utf-8",
            "public, max-age=3600, s-maxage=3600",
            None,
            &[],
            head_only,
        );
    }

    // 2. /sitemap.xml
    if path == "/sitemap.xml" {
        let db = Db::new(&env)?;
        let data = db.sitemap_data().await?;
        let xml = crate::seo::render_sitemap_xml(&ctx, &data);
        return text_response(
            xml,
            200,
            "application/xml; charset=utf-8",
            "public, max-age=300, s-maxage=300, stale-while-revalidate=3600",
            ctx.x_robots_tag(true),
            &[],
            head_only,
        );
    }

    // 3. /llms.txt
    if path == "/llms.txt" {
        let db = Db::new(&env)?;
        let authors = db.public_author_summaries().await?;
        let docs = db.public_document_index(lang.as_deref()).await?;
        let body = crate::seo::render_llms_txt(&ctx, &authors, &docs);
        return text_response(
            body,
            200,
            "text/markdown; charset=utf-8",
            "public, max-age=300, s-maxage=300, stale-while-revalidate=3600",
            ctx.x_robots_tag(true),
            &[],
            head_only,
        );
    }

    // 4. /llms-full.txt
    if path == "/llms-full.txt" {
        let db = Db::new(&env)?;
        let authors = db.public_author_summaries().await?;
        let docs = db.public_documents_full(lang.as_deref(), None).await?;
        let body = crate::seo::render_llms_full_txt(&ctx, &authors, &docs, lang.as_deref());
        return text_response(
            body,
            200,
            "text/markdown; charset=utf-8",
            "public, max-age=300, s-maxage=300, stale-while-revalidate=3600",
            ctx.x_robots_tag(true),
            &[],
            head_only,
        );
    }

    // 5. /feed.xml and /rss.xml
    if path == "/feed.xml" || path == "/rss.xml" {
        let db = Db::new(&env)?;
        let docs = db.public_documents_full(lang.as_deref(), Some(50)).await?;
        let xml = crate::seo::render_rss_xml(&ctx, &docs, lang.as_deref());
        return text_response(
            xml,
            200,
            "application/rss+xml; charset=utf-8",
            "public, max-age=300, s-maxage=300, stale-while-revalidate=3600",
            ctx.x_robots_tag(true),
            &[],
            head_only,
        );
    }

    // 6. Single document Markdown: /p/{id}.md
    if let Some(rest) = path.strip_prefix("/p/") {
        if let Some(doc_id) = rest.strip_suffix(".md") {
            if !doc_id.is_empty() && !doc_id.contains('/') {
                let db = Db::new(&env)?;
                return match db.read_document(doc_id, lang.as_deref(), None).await? {
                    None => text_response(
                        "Not Found
".to_owned(),
                        404,
                        "text/plain; charset=utf-8",
                        "no-store",
                        Some("noindex, nofollow"),
                        &[],
                        head_only,
                    ),
                    Some(Err(())) => text_response(
                        "Forbidden: document is private
".to_owned(),
                        403,
                        "text/plain; charset=utf-8",
                        "private, no-store",
                        Some("noindex, nofollow"),
                        &[],
                        head_only,
                    ),
                    Some(Ok(doc)) => {
                        let author_name = db.author_display_name(&doc.owner_id).await.ok();
                        let md = crate::seo::render_document_markdown(&ctx, &doc, author_name.as_deref());
                        let canonical_link = format!("<{}>; rel=\"canonical\"", ctx.url(&format!("/p/{}", doc.id)));
                        text_response(
                            md,
                            200,
                            "text/markdown; charset=utf-8",
                            "public, max-age=60, s-maxage=300, stale-while-revalidate=600",
                            ctx.x_robots_tag(true),
                            &[("link", &canonical_link)],
                            head_only,
                        )
                    }
                };
            }
        }
    }

    // 7. Single author Markdown: /u/{owner_id}.md
    if let Some(rest) = path.strip_prefix("/u/") {
        if let Some(owner_id) = rest.strip_suffix(".md") {
            if !owner_id.is_empty() && !owner_id.contains('/') {
                let db = Db::new(&env)?;
                let profile = db.public_user_profile(owner_id, lang.as_deref()).await?;
                let docs = db.public_documents_by_owner(owner_id, lang.as_deref()).await?;
                if profile.profile.is_none() && docs.is_empty() {
                    return text_response(
                        "Not Found
".to_owned(),
                        404,
                        "text/plain; charset=utf-8",
                        "no-store",
                        Some("noindex, nofollow"),
                        &[],
                        head_only,
                    );
                }
                let md = crate::seo::render_author_markdown(&ctx, &profile, &docs);
                let canonical_link = format!("<{}>; rel=\"canonical\"", ctx.url(&format!("/u/{owner_id}")));
                return text_response(
                    md,
                    200,
                    "text/markdown; charset=utf-8",
                    "public, max-age=60, s-maxage=300, stale-while-revalidate=600",
                    ctx.x_robots_tag(true),
                    &[("link", &canonical_link)],
                    head_only,
                );
            }
        }
    }

    // 8. Home (/)
    if path == "/" {
        if wants_markdown {
            let db = Db::new(&env)?;
            let authors = db.public_author_summaries().await?;
            let docs = db.public_document_index(lang.as_deref()).await?;
            let body = crate::seo::render_llms_txt(&ctx, &authors, &docs);
            let canonical_link = format!("<{}>; rel=\"canonical\"", ctx.url("/"));
            return text_response(
                body,
                200,
                "text/markdown; charset=utf-8",
                "public, max-age=60, s-maxage=300, stale-while-revalidate=600",
                ctx.x_robots_tag(true),
                &[("vary", "Accept"), ("link", &canonical_link)],
                head_only,
            );
        }
        let page = crate::seo::build_home_page(&ctx, lang.as_deref());
        let template = load_html_template(&env).await?;
        let link_header = format!(
            "<{}>; rel=\"canonical\", <{}>; rel=\"alternate\"; type=\"text/markdown\", <{}>; rel=\"alternate\"; type=\"application/rss+xml\"",
            page.canonical_url,
            ctx.url("/llms.txt"),
            ctx.url("/feed.xml")
        );
        return render_html_response(
            &template,
            &ctx,
            &page,
            "public, max-age=60, s-maxage=300, stale-while-revalidate=600",
            &[("vary", "Accept"), ("link", &link_header)],
            head_only,
        );
    }

    // 9. Public document page: /p/{id}
    if let Some(doc_id) = path.strip_prefix("/p/") {
        if !doc_id.is_empty() && !doc_id.contains('/') {
            let db = Db::new(&env)?;
            let outcome = db.read_document(doc_id, lang.as_deref(), None).await?;
            if wants_markdown {
                return match outcome {
                    None => text_response(
                        "Not Found
".to_owned(),
                        404,
                        "text/plain; charset=utf-8",
                        "no-store",
                        Some("noindex, nofollow"),
                        &[("vary", "Accept")],
                        head_only,
                    ),
                    Some(Err(())) => text_response(
                        "Forbidden: document is private
".to_owned(),
                        403,
                        "text/plain; charset=utf-8",
                        "private, no-store",
                        Some("noindex, nofollow"),
                        &[("vary", "Accept")],
                        head_only,
                    ),
                    Some(Ok(doc)) => {
                        let author_name = db.author_display_name(&doc.owner_id).await.ok();
                        let md = crate::seo::render_document_markdown(&ctx, &doc, author_name.as_deref());
                        let canonical_link = format!("<{}>; rel=\"canonical\"", ctx.url(&format!("/p/{}", doc.id)));
                        text_response(
                            md,
                            200,
                            "text/markdown; charset=utf-8",
                            "public, max-age=60, s-maxage=300, stale-while-revalidate=600",
                            ctx.x_robots_tag(true),
                            &[("vary", "Accept"), ("link", &canonical_link)],
                            head_only,
                        )
                    }
                };
            }

            let template = load_html_template(&env).await?;
            return match outcome {
                None => {
                    let page = crate::seo::build_noindex_page(
                        &ctx,
                        404,
                        "Not Found",
                        "The requested document does not exist.",
                        &path,
                    );
                    render_html_response(&template, &ctx, &page, "no-store", &[("vary", "Accept")], head_only)
                }
                Some(Err(())) => {
                    let page = crate::seo::build_noindex_page(
                        &ctx,
                        200,
                        "Private Document",
                        "Sign in to read this private document.",
                        &path,
                    );
                    render_html_response(
                        &template,
                        &ctx,
                        &page,
                        "private, no-store",
                        &[("vary", "Accept")],
                        head_only,
                    )
                }
                Some(Ok(doc)) => {
                    let author_name = db
                        .author_display_name(&doc.owner_id)
                        .await
                        .unwrap_or_else(|_| crate::seo::extract_author_display_name(None, None, &doc.owner_id));
                    let page = crate::seo::build_document_page(&ctx, &doc, &author_name);
                    let md_url = page
                        .markdown_url
                        .clone()
                        .unwrap_or_else(|| ctx.url(&format!("/p/{}.md", doc.id)));
                    let link_header = format!(
                        "<{}>; rel=\"canonical\", <{}>; rel=\"alternate\"; type=\"text/markdown\"",
                        page.canonical_url, md_url
                    );
                    render_html_response(
                        &template,
                        &ctx,
                        &page,
                        "public, max-age=60, s-maxage=300, stale-while-revalidate=600",
                        &[("vary", "Accept"), ("link", &link_header)],
                        head_only,
                    )
                }
            };
        }
    }

    // 10. Public author profile page: /u/{owner_id}
    if let Some(owner_id) = path.strip_prefix("/u/") {
        if !owner_id.is_empty() && !owner_id.contains('/') {
            let db = Db::new(&env)?;
            let profile = db.public_user_profile(owner_id, lang.as_deref()).await?;
            let docs = db.public_documents_by_owner(owner_id, lang.as_deref()).await?;
            if profile.profile.is_none() && docs.is_empty() {
                if wants_markdown {
                    return text_response(
                        "Not Found
".to_owned(),
                        404,
                        "text/plain; charset=utf-8",
                        "no-store",
                        Some("noindex, nofollow"),
                        &[("vary", "Accept")],
                        head_only,
                    );
                }
                let template = load_html_template(&env).await?;
                let page = crate::seo::build_noindex_page(
                    &ctx,
                    404,
                    "Author Not Found",
                    "No public profile or published articles found for this author.",
                    &path,
                );
                return render_html_response(&template, &ctx, &page, "no-store", &[("vary", "Accept")], head_only);
            }
            if wants_markdown {
                let md = crate::seo::render_author_markdown(&ctx, &profile, &docs);
                let canonical_link = format!("<{}>; rel=\"canonical\"", ctx.url(&format!("/u/{owner_id}")));
                return text_response(
                    md,
                    200,
                    "text/markdown; charset=utf-8",
                    "public, max-age=60, s-maxage=300, stale-while-revalidate=600",
                    ctx.x_robots_tag(true),
                    &[("vary", "Accept"), ("link", &canonical_link)],
                    head_only,
                );
            }
            let template = load_html_template(&env).await?;
            let page = crate::seo::build_author_page(&ctx, &profile, &docs);
            let md_url = page
                .markdown_url
                .clone()
                .unwrap_or_else(|| ctx.url(&format!("/u/{owner_id}.md")));
            let link_header = format!(
                "<{}>; rel=\"canonical\", <{}>; rel=\"alternate\"; type=\"text/markdown\"",
                page.canonical_url, md_url
            );
            return render_html_response(
                &template,
                &ctx,
                &page,
                "public, max-age=60, s-maxage=300, stale-while-revalidate=600",
                &[("vary", "Accept"), ("link", &link_header)],
                head_only,
            );
        }
    }

    // 11. Authenticated workspace routes: serve SPA shell with noindex
    if is_private_app_path(&path) {
        let template = load_html_template(&env).await?;
        let page = crate::seo::build_noindex_page(
            &ctx,
            200,
            "Workspace",
            "Docs personal writing workspace.",
            &path,
        );
        return render_html_response(&template, &ctx, &page, "private, no-store", &[], head_only);
    }

    // 12. Unknown routes -> real 404 with noindex (eliminates soft 404s)
    let template = load_html_template(&env).await?;
    let page = crate::seo::build_noindex_page(
        &ctx,
        404,
        "Not Found",
        "The requested page could not be found.",
        &path,
    );
    render_html_response(&template, &ctx, &page, "no-store", &[], head_only)
}
