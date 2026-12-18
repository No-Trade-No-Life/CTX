use std::{
    fs,
    path::{Path as FilePath, PathBuf},
    sync::{Arc, Mutex},
};

use auth_mini_axum::{AuthMiniLayer, AuthMiniVerifier};
use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Extension, Path, Query, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, Uri, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
};
use rust_embed::RustEmbed;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use thiserror::Error;
use tower_http::trace::TraceLayer;
use uuid::Uuid;

use crate::{
    ai::{self, AiTask},
    db::{
        AiConfiguration, AiRequest, AiRun, AiTaskModels, ApiKey, CreateDocumentOutcome, Database,
        DatabaseError, Document, DocumentComment, DocumentDetail, DocumentMove, DocumentReader,
        DocumentSave, MoveDocumentOutcome, NewDocument, NewDocumentComment, NormModelList,
        PublicDocumentDetail, PublicDocumentSummary, PublicUserProfile, ReadDocumentOutcome,
    },
    language::normalize_language_tag,
    resources::{ResourceError, ResourceMonitor, SystemResourcesSnapshot},
    thread_tokens::{self, CybionThreadTokenSettings, ThreadTokenVerifier},
    views::{ViewCounter, ViewEvent},
};

#[derive(Clone)]
struct AppState {
    database: Database,
    media_directory: Arc<PathBuf>,
    resources: Arc<Mutex<ResourceMonitor>>,
    views: Arc<ViewCounter>,
    auth_verifier: AuthMiniVerifier,
    thread_token_verifier: ThreadTokenVerifier,
}

#[derive(Clone, Debug)]
struct Principal {
    user_id: String,
    via_api_key: bool,
    via_thread_token: bool,
}

async fn request_auth(State(state): State<AppState>, mut request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let full_path = if path.starts_with("/api/v1/") {
        path
    } else {
        format!("/api/v1/{}", path.trim_start_matches('/'))
    };
    match request_principal(&state, request.headers()).await {
        Ok(principal) => {
            if principal.via_thread_token
                && let Err(error) = thread_tokens::authorize(
                    &state.database,
                    &principal.user_id,
                    &method,
                    &full_path,
                    thread_tokens::DEFAULT_PUBLIC_ORIGIN,
                )
            {
                return error.into_response();
            }
            request.extensions_mut().insert(principal);
            next.run(request).await
        }
        Err(error) => error.into_response(),
    }
}

async fn request_principal(state: &AppState, headers: &HeaderMap) -> Result<Principal, ApiError> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .filter(|token| !token.is_empty())
        .ok_or_else(|| ApiError::unauthorized("invalid or expired bearer token"))?;
    if let Some(rest) = token.strip_prefix("ctx_") {
        let Some((user_id, secret)) = rest
            .split_once('_')
            .filter(|(user_id, secret)| !user_id.is_empty() && !secret.is_empty())
        else {
            return Err(ApiError::unauthorized("invalid API key"));
        };
        return state
            .database
            .authenticate_api_key(user_id, &hash_secret(secret))?
            .map(|_| Principal {
                user_id: user_id.to_owned(),
                via_api_key: true,
                via_thread_token: false,
            })
            .ok_or_else(|| ApiError::unauthorized("invalid API key"));
    }
    if state.thread_token_verifier.looks_like_thread_token(token) {
        let verified = state.thread_token_verifier.verify(token).await?;
        return Ok(Principal {
            user_id: verified.user_id,
            via_api_key: false,
            via_thread_token: true,
        });
    }
    let principal = state
        .auth_verifier
        .verify(token)
        .await
        .map_err(|_| ApiError::unauthorized("invalid or expired bearer token"))?;
    Ok(Principal {
        user_id: principal.subject,
        via_api_key: false,
        via_thread_token: false,
    })
}

fn hash_secret(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

const MAX_IMAGE_UPLOAD_BYTES: usize = 10 * 1024 * 1024;
const PUBLIC_MEDIA_BASE_URL: &str = "https://docs.ntnl.io/media";

#[derive(RustEmbed)]
#[folder = "web/dist/"]
struct WebAssets;

pub fn router(database: Database, views: Arc<ViewCounter>, auth: &AuthMiniLayer) -> Router {
    router_with_thread_token_verifier(database, views, auth, ThreadTokenVerifier::new())
}

fn router_with_thread_token_verifier(
    database: Database,
    views: Arc<ViewCounter>,
    auth: &AuthMiniLayer,
    thread_token_verifier: ThreadTokenVerifier,
) -> Router {
    let media_directory = Arc::new(database.media_directory());
    let state = AppState {
        resources: Arc::new(Mutex::new(ResourceMonitor::new(database.clone()))),
        database,
        media_directory,
        views,
        auth_verifier: auth.verifier(),
        thread_token_verifier,
    };
    let private = Router::new()
        .route("/me", get(me))
        .route("/setup", post(setup_root))
        .route("/documents", get(list_documents).post(create_document))
        .route(
            "/media",
            post(upload_media).layer(DefaultBodyLimit::max(MAX_IMAGE_UPLOAD_BYTES)),
        )
        .route("/media/generate", post(generate_media))
        .route("/profile-document", post(profile_document))
        .route(
            "/documents/{document_id}",
            get(get_document).put(save_document).delete(delete_document),
        )
        .route("/documents/{document_id}/move", post(move_document))
        .route(
            "/documents/{document_id}/publication",
            get(publication_time).put(update_publication_time),
        )
        .route("/documents/{document_id}/publish", post(publish_document))
        .route(
            "/documents/{document_id}/unpublish",
            post(unpublish_document),
        )
        .route(
            "/documents/{document_id}/visibility",
            put(update_document_visibility),
        )
        .route(
            "/documents/{document_id}/readers",
            get(list_document_readers),
        )
        .route(
            "/documents/{document_id}/readers/{user_id}",
            put(grant_document_reader).delete(revoke_document_reader),
        )
        .route(
            "/documents/{document_id}/profile-summaries",
            post(trigger_profile_summaries),
        )
        .route(
            "/public-documents/{document_id}/comments",
            post(create_public_comment),
        )
        .route("/documents/{document_id}/ai", post(run_ai_task))
        .route("/admin/ai/requests", get(list_ai_requests))
        .route(
            "/admin/ai/requests/{request_id}/retry",
            post(retry_ai_request),
        )
        .route("/admin/system-resources", get(system_resources))
        .route("/api-keys", get(list_api_keys).post(create_api_key))
        .route("/api-keys/{id}", delete(delete_api_key))
        .route(
            "/settings/ai",
            get(get_ai_configuration).put(update_ai_configuration),
        )
        .route("/settings/ai/models", get(list_ai_models))
        .route("/settings/ai/test", post(test_ai_configuration))
        .route(
            "/settings/cybion-thread-token",
            get(get_cybion_thread_token_settings).put(update_cybion_thread_token_settings),
        )
        .route_layer(middleware::from_fn_with_state(state.clone(), request_auth));
    Router::new()
        .route("/.well-known/agent.md", get(agent_guide))
        .route("/api/health", get(health))
        .route("/media/{media_id}", get(public_media))
        .route("/api/public/documents", get(list_public_documents))
        .route("/api/public/documents/{document_id}", get(public_document))
        .route(
            "/api/public/documents/{document_id}/comments",
            get(public_comments),
        )
        .route(
            "/api/public/users/{owner_id}/profile",
            get(public_user_profile),
        )
        .nest("/api/v1", private)
        .fallback(static_asset)
        .with_state(state)
        .layer(TraceLayer::new_for_http())
}

async fn health() -> Json<Value> {
    Json(json!({"status": "ok", "service": "ctx"}))
}

async fn agent_guide(State(state): State<AppState>) -> Response {
    let body = thread_tokens::render_agent_guide(
        thread_tokens::DEFAULT_PUBLIC_ORIGIN,
        state.thread_token_verifier.issuer(),
    );
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/markdown; charset=utf-8")
        .header(header::CACHE_CONTROL, "public, max-age=300, s-maxage=300")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .body(Body::from(body))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

#[derive(Debug, Deserialize)]
struct CybionScopesInput {
    scopes: Vec<String>,
}

async fn get_cybion_thread_token_settings(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
) -> Result<Json<CybionThreadTokenSettings>, ApiError> {
    if principal.via_api_key || principal.via_thread_token {
        return Err(ApiError::forbidden(
            "Cybion thread token settings require a signed-in user session",
        ));
    }
    Ok(Json(thread_tokens::read_settings(
        &state.database,
        &principal.user_id,
        state.thread_token_verifier.issuer(),
        thread_tokens::DEFAULT_PUBLIC_ORIGIN,
    )?))
}

async fn update_cybion_thread_token_settings(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Json(input): Json<CybionScopesInput>,
) -> Result<Json<CybionThreadTokenSettings>, ApiError> {
    if principal.via_api_key || principal.via_thread_token {
        return Err(ApiError::forbidden(
            "Cybion thread token settings require a signed-in user session",
        ));
    }
    let scopes = thread_tokens::normalize_scopes(input.scopes)?;
    state
        .database
        .save_cybion_thread_token_scopes(&principal.user_id, &scopes)?;
    Ok(Json(thread_tokens::read_settings(
        &state.database,
        &principal.user_id,
        state.thread_token_verifier.issuer(),
        thread_tokens::DEFAULT_PUBLIC_ORIGIN,
    )?))
}

async fn me(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
) -> Result<Json<Me>, ApiError> {
    let root_user_id = state.database.root_user_id()?;
    Ok(Json(Me {
        user_id: principal.user_id.clone(),
        is_root: root_user_id.as_deref() == Some(&principal.user_id),
        setup_required: root_user_id.is_none(),
    }))
}

async fn setup_root(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
) -> Result<Json<Me>, ApiError> {
    let root_user_id = state.database.root_user_id()?;
    if let Some(root_user_id) = root_user_id {
        if root_user_id != principal.user_id {
            return Err(ApiError::forbidden(
                "root user has already been initialized",
            ));
        }
    } else {
        state.database.initialize_root_user(&principal.user_id)?;
    }
    Ok(Json(Me {
        user_id: principal.user_id,
        is_root: true,
        setup_required: false,
    }))
}

#[derive(Debug, Deserialize)]
struct CreateApiKeyInput {
    label: String,
}

#[derive(Debug, Serialize)]
struct CreatedApiKey {
    #[serde(flatten)]
    key: ApiKey,
    secret: String,
}

async fn list_api_keys(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
) -> Result<Json<Vec<ApiKey>>, ApiError> {
    Ok(Json(state.database.list_api_keys(&principal.user_id)?))
}

async fn create_api_key(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Json(input): Json<CreateApiKeyInput>,
) -> Result<(StatusCode, Json<CreatedApiKey>), ApiError> {
    let label = input.label.trim();
    if label.is_empty() || label.chars().count() > 80 {
        return Err(ApiError::bad_request("label must be 1-80 characters"));
    }
    let secret = Uuid::new_v4().simple().to_string();
    let prefix = secret[..10].to_owned();
    let key =
        state
            .database
            .create_api_key(&principal.user_id, label, &prefix, &hash_secret(&secret))?;
    Ok((
        StatusCode::CREATED,
        Json(CreatedApiKey {
            key,
            secret: format!("ctx_{}_{}", principal.user_id, secret),
        }),
    ))
}

async fn delete_api_key(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    if state.database.revoke_api_key(&principal.user_id, &id)? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}

async fn list_documents(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
) -> Result<Json<Vec<Document>>, ApiError> {
    Ok(Json(state.database.list_documents(&principal.user_id)?))
}

async fn create_document(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Json(input): Json<DocumentInput>,
) -> Result<(StatusCode, Json<DocumentDetail>), ApiError> {
    validate_document_input(&input)?;
    let source_language = source_language_or_und(input.source_language.as_deref())?;
    let outcome = state.database.create_document(&NewDocument {
        author_id: &principal.user_id,
        title: input.title.trim(),
        source_language: &source_language,
        content: input.content.as_deref().unwrap_or_default(),
        message: "Created document",
        parent_id: input.parent_id.as_deref(),
    })?;
    match outcome {
        CreateDocumentOutcome::Created(document) => Ok((StatusCode::CREATED, Json(*document))),
        CreateDocumentOutcome::MissingParent => Err(ApiError::not_found()),
        CreateDocumentOutcome::InvalidParent => Err(ApiError::bad_request(
            "parent document must be an article you own",
        )),
    }
}

#[derive(Debug, Serialize)]
struct MediaUpload {
    id: String,
    url: String,
}

#[derive(Debug, Deserialize)]
struct GenerateImageInput {
    prompt: String,
    #[serde(default)]
    size: Option<String>,
    #[serde(default)]
    quality: Option<String>,
}

#[derive(Debug, Serialize)]
struct GeneratedMedia {
    id: String,
    url: String,
    revised_prompt: Option<String>,
    model: String,
}

async fn upload_media(
    State(state): State<AppState>,
    Extension(_principal): Extension<Principal>,
    content: Bytes,
) -> Result<(StatusCode, Json<MediaUpload>), ApiError> {
    image_content_type(&content).ok_or_else(|| {
        ApiError::bad_request("only PNG, JPEG, GIF, and WebP images are supported")
    })?;
    let media_id = store_media(&state.media_directory, &content)?;
    Ok((
        StatusCode::CREATED,
        Json(MediaUpload {
            url: format!("{PUBLIC_MEDIA_BASE_URL}/{media_id}"),
            id: media_id,
        }),
    ))
}

async fn generate_media(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Json(input): Json<GenerateImageInput>,
) -> Result<(StatusCode, Json<GeneratedMedia>), ApiError> {
    let prompt = ai::normalize_image_prompt(&input.prompt).map_err(ApiError::bad_request)?;
    let size = ai::normalize_image_size(input.size.as_deref()).map_err(ApiError::bad_request)?;
    let quality =
        ai::normalize_image_quality(input.quality.as_deref()).map_err(ApiError::bad_request)?;
    let credentials = state
        .database
        .user_ai_credentials(&principal.user_id)?
        .ok_or_else(|| {
            ApiError::unavailable("Norm API token is not configured in your AI settings")
        })?;
    let generated = ai::generate_image(&credentials, &prompt, size, quality).await?;
    const MAX_GENERATED_IMAGE_BYTES: usize = 16 * 1024 * 1024;
    if generated.bytes.len() > MAX_GENERATED_IMAGE_BYTES {
        return Err(ApiError::unavailable(
            "generated image exceeds 16 MiB limit",
        ));
    }
    image_content_type(&generated.bytes).ok_or_else(|| {
        ApiError::unavailable("generated image is not a supported PNG, JPEG, GIF, or WebP")
    })?;
    let media_id = store_media(&state.media_directory, &generated.bytes)?;
    Ok((
        StatusCode::CREATED,
        Json(GeneratedMedia {
            url: format!("{PUBLIC_MEDIA_BASE_URL}/{media_id}"),
            id: media_id,
            revised_prompt: generated.revised_prompt,
            model: generated.model,
        }),
    ))
}

async fn profile_document(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
) -> Result<Json<DocumentDetail>, ApiError> {
    Ok(Json(state.database.profile_document(&principal.user_id)?))
}

async fn get_document(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Path(document_id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<DocumentDetail>, ApiError> {
    let document = require_document_owner(&state.database, &principal, &document_id)?;
    if principal.via_api_key {
        state.views.record(ViewEvent {
            document_id: document_id.as_str(),
            client: client_address(&headers),
            user_agent: user_agent(&headers),
        });
    }
    Ok(Json(document))
}

async fn save_document(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Path(document_id): Path<String>,
    Json(input): Json<DocumentUpdateInput>,
) -> Result<Json<DocumentDetail>, ApiError> {
    validate_document_update(&input)?;
    let existing = require_document_owner(&state.database, &principal, &document_id)?;
    let source_language = match input.source_language.as_deref() {
        Some(value) => source_language_or_und(Some(value))?,
        None => existing.document.source_language.clone(),
    };
    let default_message = if input.autosave {
        "Autosaved draft"
    } else {
        "Saved document"
    };
    let document = state
        .database
        .save_document(&DocumentSave {
            id: &document_id,
            author_id: &principal.user_id,
            title: input.title.trim(),
            source_language: &source_language,
            content: &input.content,
            message: input.message.as_deref().unwrap_or(default_message),
            metadata: input
                .metadata
                .as_ref()
                .unwrap_or(&existing.document.metadata),
            autosave: input.autosave,
        })?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(document))
}

async fn move_document(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Path(document_id): Path<String>,
    Json(input): Json<DocumentMoveInput>,
) -> Result<Json<DocumentDetail>, ApiError> {
    require_document_owner(&state.database, &principal, &document_id)?;
    let outcome = state.database.move_document(&DocumentMove {
        id: &document_id,
        parent_id: input.parent_id.as_deref(),
        after_id: input.after_id.as_deref(),
    })?;
    match outcome {
        MoveDocumentOutcome::Moved(document) => Ok(Json(*document)),
        MoveDocumentOutcome::Missing => Err(ApiError::not_found()),
        MoveDocumentOutcome::InvalidTarget => Err(ApiError::bad_request("invalid move target")),
    }
}

async fn delete_document(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Path(document_id): Path<String>,
) -> Result<StatusCode, ApiError> {
    require_document_owner(&state.database, &principal, &document_id)?;
    if state.database.delete_document(&document_id)? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}

async fn publication_time(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Path(document_id): Path<String>,
) -> Result<Json<PublicationTime>, ApiError> {
    require_document_owner(&state.database, &principal, &document_id)?;
    let published_at = state.database.publication_time(&document_id)?;
    Ok(Json(PublicationTime { published_at }))
}

async fn update_publication_time(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Path(document_id): Path<String>,
    Json(input): Json<PublicationTimeInput>,
) -> Result<Json<PublicationTime>, ApiError> {
    require_document_owner(&state.database, &principal, &document_id)?;
    validate_publication_time(input.published_at)?;
    let published_at = state
        .database
        .update_publication_time(&document_id, input.published_at)?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(PublicationTime {
        published_at: Some(published_at),
    }))
}

#[derive(Debug, Deserialize)]
struct PublishDocumentInput {
    visibility: String,
}

async fn publish_document(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Path(document_id): Path<String>,
    Json(input): Json<PublishDocumentInput>,
) -> Result<Json<Document>, ApiError> {
    let visibility = publication_visibility(&input.visibility)?;
    let document = require_document_owner(&state.database, &principal, &document_id)?;
    let published = state
        .database
        .publish_document(&document_id, &document.revision.id, visibility)?
        .ok_or_else(ApiError::conflict)?;
    if let Some(request_id) =
        state
            .database
            .running_ai_request_id(&document_id, &document.revision.id, "metadata", "")?
    {
        ai::spawn_request(state.database.clone(), request_id);
    }
    Ok(Json(published))
}

async fn unpublish_document(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Path(document_id): Path<String>,
) -> Result<Json<Document>, ApiError> {
    require_document_owner(&state.database, &principal, &document_id)?;
    Ok(Json(
        state
            .database
            .unpublish_document(&document_id)?
            .ok_or_else(ApiError::not_found)?,
    ))
}

async fn update_document_visibility(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Path(document_id): Path<String>,
    Json(input): Json<PublishDocumentInput>,
) -> Result<Json<Document>, ApiError> {
    let visibility = publication_visibility(&input.visibility)?;
    let existing = require_document_owner(&state.database, &principal, &document_id)?;
    if existing.document.status != "published" {
        return Err(ApiError::bad_request(
            "document must be published before changing visibility",
        ));
    }
    Ok(Json(
        state
            .database
            .set_document_visibility(&document_id, visibility)?
            .ok_or_else(ApiError::conflict)?,
    ))
}

async fn list_document_readers(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Path(document_id): Path<String>,
) -> Result<Json<Vec<DocumentReader>>, ApiError> {
    require_document_owner(&state.database, &principal, &document_id)?;
    Ok(Json(state.database.document_readers(&document_id)?))
}

async fn grant_document_reader(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Path((document_id, user_id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    require_document_owner(&state.database, &principal, &document_id)?;
    let user_id = user_id.trim();
    if user_id.is_empty() {
        return Err(ApiError::bad_request("reader user_id is required"));
    }
    state
        .database
        .grant_document_reader(&document_id, user_id)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn revoke_document_reader(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Path((document_id, user_id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    require_document_owner(&state.database, &principal, &document_id)?;
    state
        .database
        .revoke_document_reader(&document_id, user_id.trim())?;
    Ok(StatusCode::NO_CONTENT)
}

async fn trigger_profile_summaries(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Path(document_id): Path<String>,
    Json(input): Json<ProfileSummaryTaskInput>,
) -> Result<(StatusCode, Json<ProfileSummaryTaskResponse>), ApiError> {
    let document = require_document_owner(&state.database, &principal, &document_id)?;
    if document.document.kind != "profile" || document.document.status != "published" {
        return Err(ApiError::bad_request(
            "profile summaries require a published profile document",
        ));
    }
    let source_revision_id = document
        .document
        .published_revision_id
        .as_deref()
        .ok_or_else(|| ApiError::bad_request("profile document has no published revision"))?;
    let task = input
        .task
        .as_deref()
        .map(profile_summary_task_name)
        .transpose()?;
    let started = state.database.start_profile_summary_tasks(
        &document_id,
        source_revision_id,
        task.as_deref(),
    )?;
    let mut tasks = Vec::with_capacity(started.len());
    for (task_name, request_id) in started {
        ai::spawn_request(state.database.clone(), request_id);
        tasks.push(task_name);
    }
    Ok((
        StatusCode::ACCEPTED,
        Json(ProfileSummaryTaskResponse { tasks }),
    ))
}

async fn run_ai_task(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Path(document_id): Path<String>,
    Json(input): Json<AiTaskInput>,
) -> Result<Json<AiRun>, ApiError> {
    let document = require_document_owner(&state.database, &principal, &document_id)?;
    let credentials = state
        .database
        .user_ai_credentials(&principal.user_id)?
        .ok_or_else(|| {
            ApiError::unavailable("Norm API token is not configured in your AI settings")
        })?;
    let output = ai::run(&credentials, &document, input.task.clone()).await?;
    Ok(Json(state.database.record_ai_run(
        &document.document.id,
        &document.revision.id,
        input.task.as_str(),
        &output.output,
        output.proposed_content.as_deref(),
    )?))
}

async fn get_ai_configuration(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
) -> Result<Json<AiConfiguration>, ApiError> {
    if principal.via_api_key || principal.via_thread_token {
        return Err(ApiError::forbidden(
            "AI settings require a signed-in user session",
        ));
    }
    Ok(Json(
        state.database.user_ai_configuration(&principal.user_id)?,
    ))
}

async fn update_ai_configuration(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Json(input): Json<AiConfigurationInput>,
) -> Result<Json<AiConfiguration>, ApiError> {
    if principal.via_api_key || principal.via_thread_token {
        return Err(ApiError::forbidden(
            "AI settings require a signed-in user session",
        ));
    }
    let configuration = state.database.update_user_ai_configuration(
        &principal.user_id,
        &input.model,
        &input.image_model,
        &input.task_models,
        input.api_key.as_deref(),
        input.clear_api_key,
    )?;
    Ok(Json(configuration))
}

async fn list_ai_models(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
) -> Result<Json<NormModelList>, ApiError> {
    if principal.via_api_key || principal.via_thread_token {
        return Err(ApiError::forbidden(
            "AI settings require a signed-in user session",
        ));
    }
    let api_key = state
        .database
        .user_ai_credentials(&principal.user_id)?
        .map(|credentials| credentials.api_key);
    let models = ai::fetch_norm_models(api_key.as_deref()).await?;
    Ok(Json(models))
}

async fn test_ai_configuration(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Json(input): Json<AiConfigurationInput>,
) -> Result<Json<AiConfigurationTest>, ApiError> {
    if principal.via_api_key || principal.via_thread_token {
        return Err(ApiError::forbidden(
            "AI settings require a signed-in user session",
        ));
    }
    let api_key = match input
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(key) => key.to_owned(),
        None => state
            .database
            .user_ai_credentials(&principal.user_id)?
            .map(|credentials| credentials.api_key)
            .ok_or_else(|| {
                ApiError::bad_request("Norm API token is required to test AI configuration")
            })?,
    };
    let request_id = ai::test_configuration(&crate::db::AiCredentials {
        model: ai::effective_text_model(&input.model),
        image_model: ai::effective_image_model(&input.image_model),
        task_models: input.task_models.normalized(),
        api_key,
    })
    .await?;
    Ok(Json(AiConfigurationTest { request_id }))
}

async fn list_ai_requests(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
) -> Result<Json<Vec<AiRequest>>, ApiError> {
    Actor::from_principal(&state.database, &principal)?.assert_root()?;
    Ok(Json(state.database.ai_requests()?))
}

async fn retry_ai_request(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Path(request_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Actor::from_principal(&state.database, &principal)?.assert_root()?;
    if !state.database.start_retry_ai_request(&request_id)? {
        return Err(ApiError::not_found());
    }
    ai::spawn_request(state.database.clone(), request_id.clone());
    Ok(Json(json!({ "status": "running", "id": request_id })))
}

async fn system_resources(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
) -> Result<Json<SystemResourcesSnapshot>, ApiError> {
    Actor::from_principal(&state.database, &principal)?.assert_root()?;
    let mut monitor = state
        .resources
        .lock()
        .map_err(|_| ResourceError::Poisoned)?;
    Ok(Json(monitor.sample()?))
}

async fn list_public_documents(
    State(state): State<AppState>,
    Query(query): Query<PublicDocumentQuery>,
) -> Result<Json<Vec<PublicDocumentSummary>>, ApiError> {
    Ok(Json(state.database.public_documents(
        requested_language(query.language.as_deref())?.as_deref(),
    )?))
}

async fn public_document(
    State(state): State<AppState>,
    Path(document_id): Path<String>,
    Query(query): Query<PublicDocumentQuery>,
    headers: HeaderMap,
) -> Result<Json<PublicDocumentDetail>, ApiError> {
    let language = requested_language(query.language.as_deref())?;
    let viewer = optional_viewer(&state, &headers).await;
    let mut document =
        match state
            .database
            .read_document(&document_id, language.as_deref(), viewer.as_deref())?
        {
            ReadDocumentOutcome::Found(document) => *document,
            ReadDocumentOutcome::Private => {
                return Err(ApiError::forbidden("document is private"));
            }
            ReadDocumentOutcome::Missing => return Err(ApiError::not_found()),
        };
    if viewer.as_deref() != Some(document.owner_id.as_str()) {
        state.views.record(ViewEvent {
            document_id: document_id.as_str(),
            client: client_address(&headers),
            user_agent: user_agent(&headers),
        });
    }
    state.views.merge_pending(&document_id, &mut document.views);
    if document.is_translation_fallback && language.as_deref().is_some_and(is_reader_language) {
        let target_lang = language.as_deref().unwrap_or_default();
        let was_running = document.translation_status.as_deref() == Some("running");
        document.translation_status = state
            .database
            .request_public_translation(&document_id, target_lang)?
            .or(document.translation_status);
        if !was_running
            && document.translation_status.as_deref() == Some("running")
            && let Some(detail) = state.database.get_document(&document_id)?
            && let Some(pub_rev) = detail.document.published_revision_id.as_deref()
            && let Some(request_id) = state.database.running_ai_request_id(
                &document_id,
                pub_rev,
                "translate",
                target_lang,
            )?
        {
            ai::spawn_request(state.database.clone(), request_id);
        }
    }
    Ok(Json(document))
}

async fn optional_viewer(state: &AppState, headers: &HeaderMap) -> Option<String> {
    let principal = request_principal(state, headers).await.ok()?;
    if principal.via_thread_token
        && !state
            .database
            .has_cybion_thread_token_scope(&principal.user_id, thread_tokens::SCOPE_DOCUMENTS_READ)
            .unwrap_or(false)
    {
        return None;
    }
    Some(principal.user_id)
}

/// Best-effort client hint used only to deduplicate unique readers; the value
/// is hashed before it is remembered and never stored verbatim.
fn client_address(headers: &HeaderMap) -> Option<&str> {
    const FORWARDED_CLIENT_HEADERS: [&str; 3] =
        ["cf-connecting-ip", "x-forwarded-for", "x-real-ip"];
    for name in FORWARDED_CLIENT_HEADERS {
        let Some(value) = headers.get(name).and_then(|value| value.to_str().ok()) else {
            continue;
        };
        let Some(client) = value
            .split(',')
            .map(str::trim)
            .find(|client| !client.is_empty())
        else {
            continue;
        };
        return Some(client);
    }
    None
}

fn user_agent(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
}

async fn public_comments(
    State(state): State<AppState>,
    Path(document_id): Path<String>,
    Query(query): Query<PublicDocumentQuery>,
) -> Result<Json<Vec<DocumentComment>>, ApiError> {
    let language = requested_language(query.language.as_deref())?
        .ok_or_else(|| ApiError::bad_request("language is required"))?;
    Ok(Json(
        state.database.public_comments(&document_id, &language)?,
    ))
}

async fn create_public_comment(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Path(document_id): Path<String>,
    Json(input): Json<DocumentCommentInput>,
) -> Result<(StatusCode, Json<DocumentComment>), ApiError> {
    let language = normalize_language_tag(&input.language)
        .ok_or_else(|| ApiError::bad_request("language must be a BCP 47 tag"))?;
    validate_comment_input(&input)?;
    let anchor = input.anchor.as_ref();
    let comment = state
        .database
        .create_public_comment(&NewDocumentComment {
            document_id: &document_id,
            author_id: &principal.user_id,
            language: &language,
            content: input.content.trim(),
            quote: anchor.map(|anchor| anchor.quote.trim()),
            prefix: anchor.map(|anchor| anchor.prefix.as_str()),
            suffix: anchor.map(|anchor| anchor.suffix.as_str()),
        })?
        .ok_or_else(ApiError::not_found)?;
    Ok((StatusCode::CREATED, Json(comment)))
}

async fn public_user_profile(
    State(state): State<AppState>,
    Path(owner_id): Path<String>,
    Query(query): Query<PublicDocumentQuery>,
) -> Result<Json<PublicUserProfile>, ApiError> {
    let language = requested_language(query.language.as_deref())?;
    let mut profile = state
        .database
        .public_user_profile(&owner_id, language.as_deref())?;
    if let Some(document) = profile.profile.as_mut()
        && document.is_translation_fallback
        && language.as_deref().is_some_and(is_reader_language)
    {
        let target_lang = language.as_deref().unwrap_or_default();
        let was_running = document.translation_status.as_deref() == Some("running");
        document.translation_status = state
            .database
            .request_public_translation(&document.id, target_lang)?
            .or(document.translation_status.clone());
        if !was_running
            && document.translation_status.as_deref() == Some("running")
            && let Some(detail) = state.database.get_document(&document.id)?
            && let Some(pub_rev) = detail.document.published_revision_id.as_deref()
            && let Some(request_id) = state.database.running_ai_request_id(
                &document.id,
                pub_rev,
                "translate",
                target_lang,
            )?
        {
            ai::spawn_request(state.database.clone(), request_id);
        }
    }
    Ok(Json(profile))
}

async fn public_media(
    State(state): State<AppState>,
    Path(media_id): Path<String>,
) -> Result<Response, ApiError> {
    if !is_media_id(&media_id) {
        return Err(ApiError::not_found());
    }
    let content = match fs::read(state.media_directory.join(media_id)) {
        Ok(content) => content,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(ApiError::not_found());
        }
        Err(error) => return Err(ApiError::Media(error)),
    };
    let content_type = image_content_type(&content).ok_or_else(ApiError::not_found)?;
    Ok(Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, "public, max-age=31536000, immutable")
        .header("X-Content-Type-Options", "nosniff")
        .body(Body::from(content))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()))
}

fn image_content_type(content: &[u8]) -> Option<&'static str> {
    if content.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if content.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if content.starts_with(b"GIF87a") || content.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if content.starts_with(b"RIFF") && content.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

fn store_media(directory: &FilePath, content: &[u8]) -> Result<String, std::io::Error> {
    fs::create_dir_all(directory)?;
    let media_id = format!("{:x}", Sha256::digest(content));
    let path = directory.join(&media_id);
    if !path.exists() {
        fs::write(path, content)?;
    }
    Ok(media_id)
}

fn is_media_id(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

async fn static_asset(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    if path.starts_with("api/") || path.starts_with(".well-known/") {
        return StatusCode::NOT_FOUND.into_response();
    }
    let asset = WebAssets::get(path);
    if asset.is_none() && FilePath::new(path).extension().is_some() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let served_shell = asset.is_none();
    let Some(asset) = asset.or_else(|| WebAssets::get("index.html")) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let content_type = mime_guess::from_path(if path.is_empty() { "index.html" } else { path })
        .first_or_octet_stream();
    let cache_control = if !served_shell && path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(
            header::CONTENT_TYPE,
            HeaderValue::from_str(content_type.as_ref())
                .unwrap_or(HeaderValue::from_static("application/octet-stream")),
        )
        .header(header::CACHE_CONTROL, cache_control)
        .body(Body::from(asset.data.into_owned()))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

#[derive(Debug, Deserialize)]
struct DocumentInput {
    title: String,
    source_language: Option<String>,
    content: Option<String>,
    parent_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DocumentMoveInput {
    parent_id: Option<String>,
    after_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DocumentUpdateInput {
    title: String,
    source_language: Option<String>,
    content: String,
    message: Option<String>,
    metadata: Option<Value>,
    #[serde(default)]
    autosave: bool,
}

#[derive(Debug, Deserialize)]
struct PublicationTimeInput {
    published_at: i64,
}

#[derive(Debug, Serialize)]
struct PublicationTime {
    published_at: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct DocumentCommentInput {
    language: String,
    content: String,
    anchor: Option<DocumentCommentAnchorInput>,
}

#[derive(Debug, Deserialize)]
struct DocumentCommentAnchorInput {
    quote: String,
    prefix: String,
    suffix: String,
}

#[derive(Debug, Deserialize)]
struct AiTaskInput {
    task: AiTask,
}

#[derive(Debug, Deserialize)]
struct ProfileSummaryTaskInput {
    task: Option<String>,
}

#[derive(Debug, Serialize)]
struct ProfileSummaryTaskResponse {
    tasks: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct PublicDocumentQuery {
    language: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AiConfigurationInput {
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

#[derive(Debug, Serialize)]
struct AiConfigurationTest {
    request_id: Option<String>,
}

#[derive(Debug, Serialize)]
struct Me {
    user_id: String,
    is_root: bool,
    setup_required: bool,
}

#[derive(Debug)]
struct Actor {
    is_root: bool,
}

impl Actor {
    fn from_principal(database: &Database, principal: &Principal) -> Result<Self, ApiError> {
        Ok(Self {
            is_root: database.root_user_id()?.as_deref() == Some(&principal.user_id),
        })
    }

    fn assert_root(&self) -> Result<(), ApiError> {
        if self.is_root {
            Ok(())
        } else {
            Err(ApiError::forbidden("root user is required"))
        }
    }
}

fn require_document_owner(
    database: &Database,
    principal: &Principal,
    document_id: &str,
) -> Result<DocumentDetail, ApiError> {
    let document = database
        .get_document(document_id)?
        .ok_or_else(ApiError::not_found)?;
    if document.document.owner_id == principal.user_id {
        Ok(document)
    } else {
        Err(ApiError::forbidden(
            "you do not have access to this document",
        ))
    }
}

fn is_reader_language(language: &str) -> bool {
    matches!(language, "zh-CN" | "en-US")
}

fn source_language_or_und(value: Option<&str>) -> Result<String, ApiError> {
    match value {
        Some(value) => normalize_language_tag(value)
            .ok_or_else(|| ApiError::bad_request("source_language must be a BCP 47 tag")),
        None => Ok("und".to_owned()),
    }
}

fn requested_language(value: Option<&str>) -> Result<Option<String>, ApiError> {
    value
        .map(|language| {
            normalize_language_tag(language)
                .ok_or_else(|| ApiError::bad_request("language must be a BCP 47 tag"))
        })
        .transpose()
}

fn profile_summary_task_name(value: &str) -> Result<String, ApiError> {
    let task = match value {
        "all" => "all",
        "experience" | "profile_experience" => "profile_experience",
        "personality" | "profile_personality" => "profile_personality",
        "mbti" | "profile_mbti" => "profile_mbti",
        "schwartz" | "profile_schwartz" => "profile_schwartz",
        "motivations" | "profile_motivations" => "profile_motivations",
        "philosophy" | "profile_philosophy" => "profile_philosophy",
        "timeline" | "profile_timeline" => "profile_timeline",
        _ => return Err(ApiError::bad_request("unsupported profile summary task")),
    };
    Ok(task.to_owned())
}

fn validate_document_input(input: &DocumentInput) -> Result<(), ApiError> {
    if input.title.trim().is_empty() {
        return Err(ApiError::bad_request("document title is required"));
    }
    Ok(())
}

fn validate_document_update(input: &DocumentUpdateInput) -> Result<(), ApiError> {
    if input.title.trim().is_empty() {
        return Err(ApiError::bad_request("document title is required"));
    }
    Ok(())
}

fn publication_visibility(value: &str) -> Result<&str, ApiError> {
    match value {
        "public" | "private" => Ok(value),
        _ => Err(ApiError::bad_request(
            "visibility must be public or private",
        )),
    }
}

fn validate_publication_time(published_at: i64) -> Result<(), ApiError> {
    chrono::DateTime::<chrono::Utc>::from_timestamp(published_at, 0)
        .is_some()
        .then_some(())
        .ok_or_else(|| ApiError::bad_request("published_at must be a valid Unix timestamp"))
}

fn validate_comment_input(input: &DocumentCommentInput) -> Result<(), ApiError> {
    if input.content.trim().is_empty() {
        return Err(ApiError::bad_request("comment content is required"));
    }
    if input.content.chars().count() > 4_000 {
        return Err(ApiError::bad_request(
            "comment content must be at most 4000 characters",
        ));
    }
    let Some(anchor) = input.anchor.as_ref() else {
        return Ok(());
    };
    if anchor.quote.trim().is_empty() {
        return Err(ApiError::bad_request("comment anchor quote is required"));
    }
    if anchor.quote.chars().count() > 1_200
        || anchor.prefix.chars().count() > 160
        || anchor.suffix.chars().count() > 160
    {
        return Err(ApiError::bad_request("comment anchor is too long"));
    }
    Ok(())
}

#[derive(Debug, Error)]
pub(crate) enum ApiError {
    #[error("bad request: {0}")]
    BadRequest(String),
    #[error("forbidden: {0}")]
    Forbidden(String),
    #[error("not found")]
    NotFound,
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    #[error("conflict: the document changed before publication completed")]
    Conflict,
    #[error("unavailable: {0}")]
    Unavailable(String),
    #[error("database error")]
    Database(#[from] DatabaseError),
    #[error("AI request failed")]
    Ai(#[from] ai::AiError),
    #[error("system resource request failed")]
    Resource(#[from] ResourceError),
    #[error("media request failed")]
    Media(#[from] std::io::Error),
}

impl ApiError {
    #[cfg(test)]
    pub(crate) fn status_code(&self) -> StatusCode {
        match self {
            Self::BadRequest(_) => StatusCode::BAD_REQUEST,
            Self::Conflict => StatusCode::CONFLICT,
            Self::Forbidden(_) => StatusCode::FORBIDDEN,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::Unauthorized(_) => StatusCode::UNAUTHORIZED,
            Self::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
            Self::Database(_) | Self::Ai(_) | Self::Media(_) | Self::Resource(_) => {
                StatusCode::INTERNAL_SERVER_ERROR
            }
        }
    }

    pub(crate) fn bad_request(message: impl Into<String>) -> Self {
        Self::BadRequest(message.into())
    }
    pub(crate) fn forbidden(message: impl Into<String>) -> Self {
        Self::Forbidden(message.into())
    }
    fn not_found() -> Self {
        Self::NotFound
    }
    pub(crate) fn unauthorized(message: impl Into<String>) -> Self {
        Self::Unauthorized(message.into())
    }
    fn conflict() -> Self {
        Self::Conflict
    }
    pub(crate) fn unavailable(message: impl Into<String>) -> Self {
        Self::Unavailable(message.into())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match self {
            Self::BadRequest(_) => StatusCode::BAD_REQUEST,
            Self::Forbidden(_) => StatusCode::FORBIDDEN,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::Unauthorized(_) => StatusCode::UNAUTHORIZED,
            Self::Conflict => StatusCode::CONFLICT,
            Self::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
            Self::Database(_) | Self::Ai(_) | Self::Resource(_) => StatusCode::BAD_GATEWAY,
            Self::Media(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        let message = self.to_string();
        (status, Json(json!({"error": message}))).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AppState, CybionScopesInput, Principal, PublicDocumentQuery, WebAssets, agent_guide,
        client_address, get_cybion_thread_token_settings, get_document, hash_secret,
        image_content_type, is_media_id, is_reader_language, public_document, public_media,
        publication_visibility, request_principal, requested_language, source_language_or_und,
        static_asset, store_media, update_cybion_thread_token_settings,
    };
    use crate::{
        AUTH_AUDIENCE,
        db::{CreateDocumentOutcome, Database, DocumentViewStats, NewDocument},
        resources::ResourceMonitor,
        thread_tokens::{self, ThreadTokenVerifier},
        views::ViewCounter,
    };
    use axum::{
        Json,
        extract::{Extension, Path, Query, State},
        http::{HeaderMap, HeaderName, HeaderValue, StatusCode, Uri, header},
    };
    use std::sync::{Arc, Mutex};

    #[tokio::test]
    async fn serves_the_app_shell_without_cache_and_hashed_assets_immutably() {
        let shell = static_asset(Uri::from_static("/")).await;
        assert_eq!(shell.status(), StatusCode::OK);
        assert_eq!(shell.headers()[header::CACHE_CONTROL], "no-cache");

        let missing_asset = static_asset(Uri::from_static("/assets/missing.js")).await;
        assert_eq!(missing_asset.status(), StatusCode::NOT_FOUND);

        let index_html = WebAssets::get("index.html").unwrap();
        let index_html = std::str::from_utf8(&index_html.data).unwrap();
        let asset_name = index_html
            .split("/assets/")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        let asset = static_asset(Uri::try_from(format!("/assets/{asset_name}")).unwrap()).await;
        assert_eq!(asset.status(), StatusCode::OK);
        assert_eq!(
            asset.headers()[header::CACHE_CONTROL],
            "public, max-age=31536000, immutable"
        );
    }

    fn test_auth_verifier() -> auth_mini_axum::AuthMiniVerifier {
        auth_mini_axum::AuthMiniVerifier::from_issuer_background(
            "https://auth.ntnl.io",
            AUTH_AUDIENCE.to_owned(),
            auth_mini_axum::JwksCachePolicy::default(),
        )
        .unwrap()
    }

    #[test]
    fn accepts_only_public_and_private_publication_visibility() {
        assert_eq!(publication_visibility("public").unwrap(), "public");
        assert_eq!(publication_visibility("private").unwrap(), "private");
        assert!(publication_visibility("unlisted").is_err());
    }

    #[test]
    fn normalizes_requested_reader_languages() {
        assert_eq!(
            requested_language(Some("zh-cn")).unwrap().as_deref(),
            Some("zh-CN")
        );
        assert!(requested_language(Some("Chinese")).is_err());
    }

    #[test]
    fn queues_translations_only_for_supported_reader_languages() {
        assert!(is_reader_language("zh-CN"));
        assert!(is_reader_language("en-US"));
        assert!(!is_reader_language("ja-JP"));
        assert!(!is_reader_language("es-ES"));
    }

    #[test]
    fn accepts_und_only_as_an_unset_document_source_language() {
        assert_eq!(source_language_or_und(None).unwrap(), "und");
        assert_eq!(source_language_or_und(Some("ja-jp")).unwrap(), "ja-JP");
        assert!(source_language_or_und(Some("Japanese")).is_err());
    }

    #[test]
    fn accepts_supported_image_bytes_and_content_hash_identifiers() {
        assert_eq!(
            image_content_type(b"\x89PNG\r\n\x1a\nimage"),
            Some("image/png")
        );
        assert_eq!(
            image_content_type(&[0xff, 0xd8, 0xff, 0xe0]),
            Some("image/jpeg")
        );
        assert_eq!(image_content_type(b"GIF89aimage"), Some("image/gif"));
        assert_eq!(image_content_type(b"RIFF____WEBPimage"), Some("image/webp"));
        assert!(image_content_type(b"not an image").is_none());
        assert!(is_media_id(&"a".repeat(64)));
        assert!(!is_media_id(&"g".repeat(64)));
        assert!(!is_media_id(&"A".repeat(64)));
        assert!(!is_media_id("../media"));
    }

    #[tokio::test]
    async fn stored_images_are_content_addressed_and_publicly_readable() {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::open(directory.path()).unwrap();
        let media_directory = Arc::new(database.media_directory());
        let media_id = store_media(&media_directory, b"\x89PNG\r\n\x1a\nimage").unwrap();
        let response =
            public_media(
                State(AppState {
                    resources: Arc::new(Mutex::new(ResourceMonitor::new(database.clone()))),
                    database,
                    media_directory,
                    views: Arc::new(ViewCounter::new()),
                    auth_verifier: test_auth_verifier(),
                    thread_token_verifier: ThreadTokenVerifier::pinned(
                        std::collections::HashMap::new(),
                    ),
                }),
                Path(media_id),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "image/png");
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "public, max-age=31536000, immutable"
        );
    }

    fn test_state(database: Database) -> AppState {
        test_state_with_thread_tokens(
            database,
            ThreadTokenVerifier::pinned(std::collections::HashMap::new()),
        )
    }

    fn test_state_with_thread_tokens(
        database: Database,
        thread_token_verifier: ThreadTokenVerifier,
    ) -> AppState {
        AppState {
            media_directory: Arc::new(database.media_directory()),
            resources: Arc::new(Mutex::new(ResourceMonitor::new(database.clone()))),
            database,
            views: Arc::new(ViewCounter::new()),
            auth_verifier: test_auth_verifier(),
            thread_token_verifier,
        }
    }

    #[tokio::test]
    async fn api_keys_authenticate_the_private_api_without_auth_mini() {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::open(directory.path()).unwrap();
        let created = database
            .create_api_key("user-a", "Cybion", "0123456789", &hash_secret("secret"))
            .unwrap();
        let state = test_state(database);
        let headers = HeaderMap::from_iter([(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer ctx_user-a_secret"),
        )]);

        let principal = request_principal(&state, &headers).await.unwrap();
        assert_eq!(principal.user_id, "user-a");
        assert!(principal.via_api_key);

        let wrong_secret = HeaderMap::from_iter([(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer ctx_user-a-other"),
        )]);
        assert!(request_principal(&state, &wrong_secret).await.is_err());

        let wrong_user = HeaderMap::from_iter([(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer ctx_user-b_secret"),
        )]);
        assert!(request_principal(&state, &wrong_user).await.is_err());

        assert!(
            state
                .database
                .revoke_api_key("user-a", &created.id)
                .unwrap()
        );
        assert!(request_principal(&state, &headers).await.is_err());
    }

    #[test]
    fn prefers_cloudflare_client_headers_for_unique_reader_dedup() {
        let headers = HeaderMap::from_iter([
            (
                HeaderName::from_static("x-forwarded-for"),
                HeaderValue::from_static("198.51.100.9, 10.0.0.1"),
            ),
            (
                HeaderName::from_static("cf-connecting-ip"),
                HeaderValue::from_static("203.0.113.7"),
            ),
        ]);
        assert_eq!(client_address(&headers), Some("203.0.113.7"));

        let headers = HeaderMap::from_iter([(
            HeaderName::from_static("x-forwarded-for"),
            HeaderValue::from_static("198.51.100.9, 10.0.0.1"),
        )]);
        assert_eq!(client_address(&headers), Some("198.51.100.9"));
        assert_eq!(client_address(&HeaderMap::new()), None);
    }

    #[tokio::test]
    async fn public_document_reads_are_counted_in_memory_and_served_with_the_pending_total() {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::open(directory.path()).unwrap();
        let CreateDocumentOutcome::Created(article) = database
            .create_document(&NewDocument {
                author_id: "author-a",
                title: "Counted article",
                source_language: "en-US",
                content: "# Counted",
                message: "Created document",
                parent_id: None,
            })
            .unwrap()
        else {
            panic!("expected the document to be created");
        };
        database
            .publish_document(&article.document.id, &article.revision.id, "public")
            .unwrap();
        let state = test_state(database);
        let reader_headers = HeaderMap::from_iter([
            (
                header::USER_AGENT,
                HeaderValue::from_static("Mozilla/5.0 (X11; Linux x86_64)"),
            ),
            (
                HeaderName::from_static("cf-connecting-ip"),
                HeaderValue::from_static("203.0.113.7"),
            ),
        ]);

        let first = public_document(
            State(state.clone()),
            Path(article.document.id.clone()),
            Query(PublicDocumentQuery { language: None }),
            reader_headers.clone(),
        )
        .await
        .unwrap();
        assert_eq!(first.0.views.total, 1);
        assert_eq!(first.0.views.human, 1);
        assert_eq!(first.0.views.unique_human, 1);

        // The same reader again counts as a read but not as a new unique one.
        let second = public_document(
            State(state.clone()),
            Path(article.document.id.clone()),
            Query(PublicDocumentQuery { language: None }),
            reader_headers,
        )
        .await
        .unwrap();
        assert_eq!(second.0.views.total, 2);
        assert_eq!(second.0.views.unique_human, 1);

        // Machine agents count as reads but not as human or unique readers.
        let agent_headers =
            HeaderMap::from_iter([(header::USER_AGENT, HeaderValue::from_static("GPTBot/1.0"))]);
        let third = public_document(
            State(state),
            Path(article.document.id),
            Query(PublicDocumentQuery { language: None }),
            agent_headers,
        )
        .await
        .unwrap();
        assert_eq!(third.0.views.total, 3);
        assert_eq!(third.0.views.human, 2);
        assert_eq!(third.0.views.unique_human, 1);
    }

    #[tokio::test]
    async fn api_key_document_reads_are_counted_while_editor_sessions_are_not() {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::open(directory.path()).unwrap();
        let CreateDocumentOutcome::Created(article) = database
            .create_document(&NewDocument {
                author_id: "author-a",
                title: "Agent-read article",
                source_language: "en-US",
                content: "# Agent",
                message: "Created document",
                parent_id: None,
            })
            .unwrap()
        else {
            panic!("expected the document to be created");
        };
        let state = test_state(database);
        let document_id = article.document.id.clone();

        let agent = Principal {
            user_id: "author-a".to_owned(),
            via_api_key: true,
            via_thread_token: false,
        };
        let response = get_document(
            State(state.clone()),
            Extension(agent),
            Path(document_id.clone()),
            HeaderMap::new(),
        )
        .await
        .unwrap();
        assert_eq!(response.0.document.id, document_id);
        let mut views = DocumentViewStats::default();
        state.views.merge_pending(&document_id, &mut views);
        assert_eq!(views.total, 1);
        assert_eq!(views.human, 0);

        // Editor sessions of the owner keep the read path free of counting.
        let editor = Principal {
            user_id: "author-a".to_owned(),
            via_api_key: false,
            via_thread_token: false,
        };
        let response = get_document(
            State(state.clone()),
            Extension(editor),
            Path(document_id.clone()),
            HeaderMap::new(),
        )
        .await
        .unwrap();
        assert_eq!(response.0.document.id, document_id);
        let mut views = DocumentViewStats::default();
        state.views.merge_pending(&document_id, &mut views);
        assert_eq!(views.total, 1);
    }

    #[tokio::test]
    async fn well_known_agent_guide_and_thread_token_settings_work_as_expected() {
        use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
        use ed25519_dalek::{Signer, SigningKey};

        let directory = tempfile::tempdir().unwrap();
        let database = Database::open(directory.path()).unwrap();
        let signing_key = SigningKey::from_bytes(&[42u8; 32]);
        let mut keys = std::collections::HashMap::new();
        keys.insert("k1".to_owned(), signing_key.verifying_key());
        let state = test_state_with_thread_tokens(database, ThreadTokenVerifier::pinned(keys));

        // Guide endpoint returns markdown and unknown /.well-known/* returns 404.
        let guide_response = agent_guide(State(state.clone())).await;
        assert_eq!(guide_response.status(), StatusCode::OK);
        assert_eq!(
            guide_response.headers()[header::CONTENT_TYPE],
            "text/markdown; charset=utf-8"
        );
        let guide_body = axum::body::to_bytes(guide_response.into_body(), usize::MAX)
            .await
            .unwrap();
        let guide_text = String::from_utf8(guide_body.to_vec()).unwrap();
        assert!(guide_text.contains("/settings/cybion"));
        assert!(guide_text.contains("documents:read"));

        let missing_response = static_asset(Uri::from_static("/.well-known/unknown")).await;
        assert_eq!(missing_response.status(), StatusCode::NOT_FOUND);

        // Mint a valid thread token for user-a.
        let now = chrono::Utc::now().timestamp();
        let header_b64 = URL_SAFE_NO_PAD.encode(
            serde_json::to_vec(&serde_json::json!({
                "alg": "EdDSA",
                "typ": "JWT",
                "kid": "k1",
            }))
            .unwrap(),
        );
        let payload_b64 = URL_SAFE_NO_PAD.encode(
            serde_json::to_vec(&serde_json::json!({
                "iss": thread_tokens::CYBION_ISSUER,
                "sub": "thread-42",
                "user_id": "user-a",
                "exp": now + 60,
            }))
            .unwrap(),
        );
        let signing_input = format!("{header_b64}.{payload_b64}");
        let sig_b64 = URL_SAFE_NO_PAD.encode(signing_key.sign(signing_input.as_bytes()).to_bytes());
        let token = format!("{signing_input}.{sig_b64}");
        let auth_headers = HeaderMap::from_iter([(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
        )]);

        let principal = request_principal(&state, &auth_headers).await.unwrap();
        assert_eq!(principal.user_id, "user-a");
        assert!(principal.via_thread_token);
        assert!(!principal.via_api_key);

        // Thread token and API key cannot manage Cybion settings.
        let tt_settings =
            get_cybion_thread_token_settings(State(state.clone()), Extension(principal.clone()))
                .await;
        assert_eq!(
            tt_settings.unwrap_err().status_code(),
            StatusCode::FORBIDDEN
        );

        let api_key_principal = Principal {
            user_id: "user-a".to_owned(),
            via_api_key: true,
            via_thread_token: false,
        };
        let ak_settings =
            get_cybion_thread_token_settings(State(state.clone()), Extension(api_key_principal))
                .await;
        assert_eq!(
            ak_settings.unwrap_err().status_code(),
            StatusCode::FORBIDDEN
        );

        // Human session can read and update scopes.
        let human = Principal {
            user_id: "user-a".to_owned(),
            via_api_key: false,
            via_thread_token: false,
        };
        let initial =
            get_cybion_thread_token_settings(State(state.clone()), Extension(human.clone()))
                .await
                .unwrap();
        assert!(initial.0.scopes.is_empty());

        let updated = update_cybion_thread_token_settings(
            State(state.clone()),
            Extension(human),
            Json(CybionScopesInput {
                scopes: vec!["documents:read".to_owned(), "media:write".to_owned()],
            }),
        )
        .await
        .unwrap();
        assert_eq!(updated.0.scopes, vec!["documents:read", "media:write"]);

        // Private document read honors documents:read scope on public_document.
        let CreateDocumentOutcome::Created(article) = state
            .database
            .create_document(&NewDocument {
                author_id: "user-a",
                title: "Private doc",
                source_language: "en-US",
                content: "# Secret",
                message: "Created",
                parent_id: None,
            })
            .unwrap()
        else {
            panic!("expected document creation");
        };
        state
            .database
            .publish_document(&article.document.id, &article.revision.id, "private")
            .unwrap();

        let allowed = public_document(
            State(state.clone()),
            Path(article.document.id.clone()),
            Query(PublicDocumentQuery { language: None }),
            auth_headers.clone(),
        )
        .await;
        assert!(allowed.is_ok());

        // Removing documents:read denies private document access via Thread Token.
        state
            .database
            .save_cybion_thread_token_scopes("user-a", &["media:write".to_owned()])
            .unwrap();
        let denied = public_document(
            State(state),
            Path(article.document.id),
            Query(PublicDocumentQuery { language: None }),
            auth_headers,
        )
        .await;
        assert_eq!(denied.unwrap_err().status_code(), StatusCode::FORBIDDEN);
    }
}
