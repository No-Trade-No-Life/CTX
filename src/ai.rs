use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::Duration;

use base64::Engine;
use reqwest::header::HeaderMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

use crate::{
    db::{AiCredentials, AiRequest, Database, DocumentDetail, NormModelList, PublishedMetadata},
    language::normalize_language_tag,
};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AiTask {
    Metadata,
    DetectLanguage,
    Polish,
}

impl AiTask {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Metadata => "metadata",
            Self::DetectLanguage => "detect_language",
            Self::Polish => "polish",
        }
    }
}

#[derive(Clone, Debug)]
pub struct AiOutput {
    pub output: String,
    pub proposed_content: Option<String>,
}

#[derive(Clone, Debug)]
pub struct DocumentTranslation {
    pub title: String,
    pub content: String,
    pub metadata: PublishedMetadata,
}

pub const NORM_ORIGIN: &str = "https://norm.ntnl.io";
pub const NORM_BASE_URL: &str = "https://norm.ntnl.io/v1";
pub const DEFAULT_TEXT_MODEL: &str = "deepseek-v4.1-flash";
pub const DEFAULT_IMAGE_MODEL: &str = "gpt-image-1.5";
pub const MAX_IMAGE_PROMPT_CHARS: usize = 4000;

#[must_use]
pub fn effective_text_model(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        DEFAULT_TEXT_MODEL.to_owned()
    } else {
        trimmed.to_owned()
    }
}

#[must_use]
pub fn effective_image_model(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        DEFAULT_IMAGE_MODEL.to_owned()
    } else {
        trimmed.to_owned()
    }
}

#[derive(Clone, Debug)]
pub struct GeneratedImage {
    pub bytes: Vec<u8>,
    pub revised_prompt: Option<String>,
    pub model: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct SuggestedImagePrompt {
    pub prompt: String,
    pub alt: String,
    pub size: String,
    pub model: String,
}

#[derive(Clone, Debug)]
pub struct DocumentMetadata {
    pub metadata: PublishedMetadata,
    pub inferred_language: String,
}

#[derive(Clone, Debug)]
struct AiResponse<T> {
    value: T,
    openai_lb_request_id: Option<String>,
}

#[derive(Debug, Error)]
pub enum AiError {
    #[error("the configured AI service could not be reached")]
    Request(#[from] reqwest::Error),
    #[error("the configured AI service rejected the request: {message}")]
    Rejected {
        message: String,
        openai_lb_request_id: Option<String>,
    },
    #[error("the configured AI service returned an unreadable response")]
    Response {
        openai_lb_request_id: Option<String>,
    },
}

impl AiError {
    fn unreadable_response() -> Self {
        Self::Response {
            openai_lb_request_id: None,
        }
    }

    fn with_request_id(self, openai_lb_request_id: Option<String>) -> Self {
        match self {
            Self::Rejected {
                message,
                openai_lb_request_id: existing,
            } => Self::Rejected {
                message,
                openai_lb_request_id: existing.or(openai_lb_request_id),
            },
            Self::Response {
                openai_lb_request_id: existing,
            } => Self::Response {
                openai_lb_request_id: existing.or(openai_lb_request_id),
            },
            error => error,
        }
    }

    fn openai_lb_request_id(&self) -> Option<&str> {
        match self {
            Self::Rejected {
                openai_lb_request_id,
                ..
            }
            | Self::Response {
                openai_lb_request_id,
            } => openai_lb_request_id.as_deref(),
            Self::Request(_) => None,
        }
    }
}

#[derive(Debug)]
struct AiRequestCompletion {
    summary: String,
    openai_lb_request_id: Option<String>,
}

#[derive(Debug)]
struct AiRequestFailure {
    message: String,
    openai_lb_request_id: Option<String>,
}

impl AiRequestFailure {
    fn without_request_id(error: impl std::fmt::Display) -> Self {
        Self {
            message: error.to_string(),
            openai_lb_request_id: None,
        }
    }

    fn with_request_id(
        error: impl std::fmt::Display,
        openai_lb_request_id: Option<String>,
    ) -> Self {
        Self {
            message: error.to_string(),
            openai_lb_request_id,
        }
    }
}

impl From<AiError> for AiRequestFailure {
    fn from(error: AiError) -> Self {
        Self {
            message: error.to_string(),
            openai_lb_request_id: error.openai_lb_request_id().map(str::to_owned),
        }
    }
}

#[derive(Debug, Deserialize)]
struct TranslationOutput {
    title: String,
    content: String,
    metadata: PublishedMetadata,
}

#[derive(Debug, Deserialize)]
struct MetadataOutput {
    inferred_lang: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    short_summary: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    inferred_date: String,
    #[serde(default)]
    key_points: Vec<String>,
    #[serde(default)]
    audience: String,
}

pub async fn run(
    credentials: &AiCredentials,
    document: &DocumentDetail,
    task: AiTask,
) -> Result<AiOutput, AiError> {
    let system = system_prompt(&task);
    let content = format!(
        "Document kind: {}\nDocument title: {}\n\nDocument Markdown:\n{}",
        document.document.kind, document.document.title, document.revision.content
    );
    let model = credentials.model_for(task.as_str());
    let output = request_output(credentials, &model, &system, &content).await?;
    let proposed_content = matches!(task, AiTask::Polish).then(|| output.value.clone());
    Ok(AiOutput {
        output: output.value,
        proposed_content,
    })
}

pub async fn test_configuration(credentials: &AiCredentials) -> Result<Option<String>, AiError> {
    let model = credentials.model_for("general");
    request_output(
        credentials,
        &model,
        "Respond with exactly the word OK.",
        "Configuration test.",
    )
    .await
    .map(|response| response.openai_lb_request_id)
}

/// Fetches the selectable Norm text and image models for the given optional user token.
///
/// # Errors
/// Returns an `AiError` if Norm's model catalog cannot be fetched.
pub async fn fetch_norm_models(api_key: Option<&str>) -> Result<NormModelList, AiError> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .build()?;
    let mut market_kinds: HashMap<String, String> = HashMap::new();
    let mut market_ids: Vec<String> = Vec::new();
    if let Ok(response) = client
        .get(format!("{NORM_ORIGIN}/api/v1/market"))
        .send()
        .await
        && response.status().is_success()
        && let Ok(market) = response.json::<Value>().await
        && let Some(models) = market.get("models").and_then(Value::as_array)
    {
        for item in models {
            if let Some(id) = item.get("id").and_then(Value::as_str) {
                market_ids.push(id.to_owned());
                if let Some(kind) = item.get("kind").and_then(Value::as_str) {
                    market_kinds.insert(id.to_owned(), kind.to_owned());
                }
            }
        }
    }
    let mut catalog_prefixes: Vec<(String, String)> = Vec::new();
    if let Ok(response) = client
        .get(format!("{NORM_ORIGIN}/api/v1/model-catalog"))
        .send()
        .await
        && response.status().is_success()
        && let Ok(catalog) = response.json::<Value>().await
        && let Some(models) = catalog.get("models").and_then(Value::as_array)
    {
        for item in models {
            if let (Some(prefix), Some(kind)) = (
                item.get("match").and_then(Value::as_str),
                item.get("kind").and_then(Value::as_str),
            ) {
                catalog_prefixes.push((prefix.to_ascii_lowercase(), kind.to_owned()));
            }
        }
    }
    if let Some(token) = api_key.map(str::trim).filter(|value| !value.is_empty())
        && let Ok(response) = client
            .get(format!("{NORM_BASE_URL}/models"))
            .bearer_auth(token)
            .send()
            .await
        && response.status().is_success()
        && let Ok(payload) = response.json::<Value>().await
        && let Some(data) = payload.get("data").and_then(Value::as_array)
    {
        let mut ids: Vec<String> = data
            .iter()
            .filter_map(|item| item.get("id").and_then(Value::as_str))
            .map(str::to_owned)
            .collect();
        let market_rank: HashMap<&str, usize> = market_ids
            .iter()
            .enumerate()
            .map(|(index, id)| (id.as_str(), index))
            .collect();
        ids.sort_by(|left, right| {
            match (
                market_rank.get(left.as_str()),
                market_rank.get(right.as_str()),
            ) {
                (Some(left_rank), Some(right_rank)) => left_rank.cmp(right_rank),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => left.cmp(right),
            }
        });
        let (text_models, image_models) = split_norm_models(&ids, &market_kinds, &catalog_prefixes);
        return Ok(NormModelList {
            source: "token".to_owned(),
            text_models,
            image_models,
        });
    }
    if market_ids.is_empty() {
        return Err(AiError::Rejected {
            message: "Failed to load model list from Norm".to_owned(),
            openai_lb_request_id: None,
        });
    }
    let (text_models, image_models) =
        split_norm_models(&market_ids, &market_kinds, &catalog_prefixes);
    Ok(NormModelList {
        source: "market".to_owned(),
        text_models,
        image_models,
    })
}

fn classify_norm_model(
    id: &str,
    market_kinds: &HashMap<String, String>,
    catalog_prefixes: &[(String, String)],
) -> Option<&'static str> {
    let raw = id.trim();
    if raw.is_empty() {
        return None;
    }
    let kind_from = |kind: &str| match kind {
        "chat" => Some("chat"),
        "image" => Some("image"),
        _ => None,
    };
    if let Some(kind) = market_kinds.get(raw) {
        return kind_from(kind.as_str());
    }
    let lower = raw.to_ascii_lowercase();
    let short = lower.rsplit('/').next().unwrap_or(&lower);
    let mut best: Option<(usize, &str)> = None;
    for (prefix, kind) in catalog_prefixes {
        let matched = lower == *prefix
            || lower.starts_with(&format!("{prefix}-"))
            || short == *prefix
            || short.starts_with(&format!("{prefix}-"));
        if matched && best.is_none_or(|(len, _)| prefix.len() > len) {
            best = Some((prefix.len(), kind.as_str()));
        }
    }
    if let Some((_, kind)) = best {
        return kind_from(kind);
    }
    if short.contains("image")
        || short.contains("imagen")
        || short.contains("flux")
        || short.contains("dall-e")
    {
        return Some("image");
    }
    if short.contains("tts")
        || short.contains("asr")
        || short.contains("whisper")
        || short.contains("embedding")
        || short.contains("video")
        || short.contains("search")
        || short.contains("audio")
        || short.contains("speech")
        || short.contains("cosyvoice")
        || short.contains("eleven")
    {
        return None;
    }
    Some("chat")
}

fn split_norm_models(
    ids: &[String],
    market_kinds: &HashMap<String, String>,
    catalog_prefixes: &[(String, String)],
) -> (Vec<String>, Vec<String>) {
    let mut seen = HashSet::new();
    let mut text_models = Vec::new();
    let mut image_models = Vec::new();
    for id in ids {
        let trimmed = id.trim();
        if trimmed.is_empty() || !seen.insert(trimmed.to_owned()) {
            continue;
        }
        match classify_norm_model(trimmed, market_kinds, catalog_prefixes) {
            Some("chat") => text_models.push(trimmed.to_owned()),
            Some("image") => image_models.push(trimmed.to_owned()),
            _ => {}
        }
    }
    (text_models, image_models)
}

/// Validates and trims an image generation prompt.
///
/// # Errors
/// Returns an error message when the prompt is empty or exceeds the character limit.
pub fn normalize_image_prompt(prompt: &str) -> Result<String, String> {
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return Err("prompt is required".to_owned());
    }
    if trimmed.chars().count() > MAX_IMAGE_PROMPT_CHARS {
        return Err(format!(
            "prompt exceeds {MAX_IMAGE_PROMPT_CHARS} characters"
        ));
    }
    Ok(trimmed.to_owned())
}

/// Validates the requested image dimensions.
///
/// # Errors
/// Returns an error message when `size` is not one of the supported presets.
pub fn normalize_image_size(size: Option<&str>) -> Result<&'static str, String> {
    match size.map(str::trim).filter(|value| !value.is_empty()) {
        None | Some("1536x1024") => Ok("1536x1024"),
        Some("1024x1024") => Ok("1024x1024"),
        Some("1024x1536") => Ok("1024x1536"),
        Some("auto") => Ok("auto"),
        Some(_) => Err("size must be one of 1536x1024, 1024x1024, 1024x1536, or auto".to_owned()),
    }
}

/// Validates the requested image quality preset.
///
/// # Errors
/// Returns an error message when `quality` is not one of the supported presets.
pub fn normalize_image_quality(quality: Option<&str>) -> Result<&'static str, String> {
    match quality.map(str::trim).filter(|value| !value.is_empty()) {
        None | Some("medium") => Ok("medium"),
        Some("low") => Ok("low"),
        Some("high") => Ok("high"),
        Some("auto") => Ok("auto"),
        Some(_) => Err("quality must be one of low, medium, high, or auto".to_owned()),
    }
}

const MAX_PROMPT_CONTEXT_BEFORE_CHARS: usize = 10_000;
const MAX_PROMPT_CONTEXT_AFTER_CHARS: usize = 6_000;

fn truncate_before_context(text: &str) -> String {
    let trimmed = text.trim();
    let count = trimmed.chars().count();
    if count <= MAX_PROMPT_CONTEXT_BEFORE_CHARS {
        return trimmed.to_owned();
    }
    let head: String = trimmed.chars().take(2_000).collect();
    let tail: String = trimmed.chars().skip(count.saturating_sub(8_000)).collect();
    format!("{}\n\n[...]\n\n{}", head.trim_end(), tail.trim_start())
}

fn truncate_after_context(text: &str) -> String {
    let trimmed = text.trim();
    let count = trimmed.chars().count();
    if count <= MAX_PROMPT_CONTEXT_AFTER_CHARS {
        return trimmed.to_owned();
    }
    let head: String = trimmed.chars().take(5_000).collect();
    let tail: String = trimmed.chars().skip(count.saturating_sub(1_000)).collect();
    format!("{}\n\n[...]\n\n{}", head.trim_end(), tail.trim_start())
}

/// Builds the prompt-suggestion input combining document title, full-article excerpts,
/// and the exact insertion marker.
///
/// # Errors
/// Returns an error message when all inputs are empty.
pub fn build_image_prompt_context(
    title: &str,
    before: &str,
    after: &str,
) -> Result<String, String> {
    let title = title.trim();
    let before = truncate_before_context(before);
    let after = truncate_after_context(after);
    if title.is_empty() && before.is_empty() && after.is_empty() {
        return Err("document context is required to suggest an illustration prompt".to_owned());
    }
    Ok(format!(
        "Document title:\n{title}\n\nArticle content with exact insertion point marked by [[INSERT_ILLUSTRATION_HERE]]:\n{before}\n\n[[INSERT_ILLUSTRATION_HERE]]\n\n{after}"
    ))
}

fn suggest_image_prompt_instructions() -> &'static str {
    "You are Docs' visual editorial assistant. Read the article title, full content, and the exact insertion marker [[INSERT_ILLUSTRATION_HERE]]. Design one clear explanatory illustration (diagram, conceptual visual, or editorial schematic) that directly clarifies the idea, mechanism, architecture, comparison, or workflow right at the insertion point while staying coherent with the entire article. Return JSON only with these fields: prompt (string: a self-contained, detailed visual prompt for an image generation model specifying the core explanatory concept, spatial layout/composition, visual metaphors or diagram elements, clean modern editorial illustration style, balanced lighting and palette; avoid cluttered paragraphs of text inside the image, and if short labels are helpful, keep them minimal and in the same language as the article), alt (string: a concise 10-40 character caption / Markdown alt text in the same language as the article describing what the illustration explains), and size (one of \"1536x1024\", \"1024x1024\", or \"1024x1536\"; prefer \"1536x1024\" for horizontal flows/diagrams, \"1024x1024\" for symmetric concepts, and \"1024x1536\" for vertical hierarchies)."
}

#[derive(Debug, Deserialize)]
struct SuggestedImagePromptOutput {
    prompt: String,
    #[serde(default)]
    alt: String,
    #[serde(default)]
    size: String,
}

fn parse_suggested_image_prompt(
    output: &str,
    model: &str,
) -> Result<SuggestedImagePrompt, AiError> {
    let value = structured_output_value(output, "prompt")?;
    let parsed: SuggestedImagePromptOutput =
        serde_json::from_value(value).map_err(|_| AiError::unreadable_response())?;
    let raw_prompt = parsed.prompt.trim();
    if raw_prompt.is_empty() {
        return Err(AiError::unreadable_response());
    }
    let prompt: String = raw_prompt.chars().take(MAX_IMAGE_PROMPT_CHARS).collect();
    let alt = parsed
        .alt
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(['[', ']'], "");
    let size = match parsed.size.trim() {
        "1536x1024" => "1536x1024",
        "1024x1024" => "1024x1024",
        "1024x1536" => "1024x1536",
        _ => "1536x1024",
    }
    .to_owned();
    Ok(SuggestedImagePrompt {
        prompt,
        alt,
        size,
        model: model.to_owned(),
    })
}

/// Uses the user's configured Norm text model to draft an explanatory illustration prompt
/// tailored to the full article and exact insertion position.
///
/// # Errors
/// Returns an `AiError` if the upstream text model call fails or returns an unreadable response.
pub async fn suggest_image_prompt(
    credentials: &AiCredentials,
    context: &str,
) -> Result<SuggestedImagePrompt, AiError> {
    let model = credentials.model_for("general");
    let response = request_output(
        credentials,
        &model,
        suggest_image_prompt_instructions(),
        context,
    )
    .await?;
    let request_id = response.openai_lb_request_id;
    parse_suggested_image_prompt(&response.value, &model)
        .map_err(|error| error.with_request_id(request_id))
}

/// Calls Norm's `/images/generations` endpoint directly.
///
/// # Errors
/// Returns an `AiError` if the upstream request fails, rejects the prompt, or returns invalid image data.
pub async fn generate_image(
    credentials: &AiCredentials,
    prompt: &str,
    size: &str,
    quality: &str,
) -> Result<GeneratedImage, AiError> {
    let model = effective_image_model(&credentials.image_model);
    let endpoint = format!("{NORM_BASE_URL}/images/generations");
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(180))
        .build()?;
    let response = client
        .post(endpoint)
        .bearer_auth(&credentials.api_key)
        .json(&json!({
            "model": model,
            "prompt": prompt,
            "n": 1,
            "size": size,
            "quality": quality,
            "output_format": "png",
            "response_format": "b64_json",
        }))
        .send()
        .await?;
    let openai_lb_request_id = openai_lb_request_id(response.headers());
    if !response.status().is_success() {
        let body = response.text().await?;
        let message = upstream_error_message(&body).unwrap_or(body);
        return Err(AiError::Rejected {
            message,
            openai_lb_request_id,
        });
    }
    let body = response.text().await?;
    let (bytes, revised_prompt) =
        parse_image_generation_response(&body).map_err(|message| AiError::Rejected {
            message,
            openai_lb_request_id: openai_lb_request_id.clone(),
        })?;
    Ok(GeneratedImage {
        bytes,
        revised_prompt,
        model,
    })
}

fn upstream_error_message(body: &str) -> Option<String> {
    let value: Value = serde_json::from_str(body).ok()?;
    value
        .get("error")
        .and_then(|err| err.get("message").or(Some(err)))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn parse_image_generation_response(body: &str) -> Result<(Vec<u8>, Option<String>), String> {
    let value: Value =
        serde_json::from_str(body).map_err(|_| "image response is not valid JSON".to_owned())?;
    let item = value
        .get("data")
        .and_then(Value::as_array)
        .and_then(|items| items.first())
        .ok_or_else(|| {
            upstream_error_message(body)
                .unwrap_or_else(|| "image response is missing data".to_owned())
        })?;
    let raw_b64 = item
        .get("b64_json")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| "image response is missing b64_json".to_owned())?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(raw_b64)
        .map_err(|err| format!("failed to decode generated image base64: {err}"))?;
    let revised_prompt = item
        .get("revised_prompt")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned);
    Ok((bytes, revised_prompt))
}

async fn translate_document(
    credentials: &AiCredentials,
    document: &DocumentDetail,
    source_language: &str,
    target_language: &str,
    source_metadata: &PublishedMetadata,
) -> Result<AiResponse<DocumentTranslation>, AiError> {
    let instructions = translation_instructions(source_language, target_language);
    let content = format!(
        "Source language: {source_language}\nTarget language: {target_language}\n\nDocument title:\n{}\n\nDocument Markdown:\n{}\n\nSource editorial metadata JSON:\n{}",
        document.document.title,
        document.revision.content,
        serde_json::to_string(source_metadata).map_err(|_| AiError::Response {
            openai_lb_request_id: None,
        })?
    );
    let model = credentials.model_for("translate");
    let output = request_output(credentials, &model, &instructions, &content).await?;
    let openai_lb_request_id = output.openai_lb_request_id;
    let value = translation_from_output(&output.value, &document.document.kind)
        .map_err(|error| error.with_request_id(openai_lb_request_id.clone()))?;
    Ok(AiResponse {
        value,
        openai_lb_request_id,
    })
}

async fn extract_document_metadata(
    credentials: &AiCredentials,
    document: &DocumentDetail,
) -> Result<AiResponse<DocumentMetadata>, AiError> {
    let instructions = metadata_instructions();
    let content = metadata_input(document);
    let model = credentials.model_for("metadata");
    let output = request_output(credentials, &model, &instructions, &content).await?;
    let openai_lb_request_id = output.openai_lb_request_id;
    let value = metadata_from_output(&output.value)
        .map_err(|error| error.with_request_id(openai_lb_request_id.clone()))?;
    Ok(AiResponse {
        value,
        openai_lb_request_id,
    })
}

fn response_preview(output: &str) -> String {
    let compact = output.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut preview = compact.chars().take(240).collect::<String>();
    if compact.chars().count() > 240 {
        preview.push('…');
    }
    preview
}

fn json_value_from_output(output: &str) -> Result<Value, AiError> {
    let trimmed = output.trim();
    let unwrapped = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```JSON"))
        .map(|value| value.strip_suffix("```").unwrap_or(value).trim())
        .unwrap_or(trimmed);
    serde_json::from_str(unwrapped)
        .or_else(|_| {
            trimmed
                .char_indices()
                .filter(|(_, character)| matches!(character, '{' | '['))
                .find_map(|(index, _)| {
                    serde_json::Deserializer::from_str(&trimmed[index..])
                        .into_iter::<Value>()
                        .next()
                        .and_then(Result::ok)
                })
                .ok_or_else(|| serde_json::Error::io(std::io::Error::other("no JSON value")))
        })
        .map_err(|_| AiError::unreadable_response())
}

fn structured_output_value(output: &str, required_field: &str) -> Result<Value, AiError> {
    let value = json_value_from_output(output)?;
    if value.get(required_field).is_some() {
        return Ok(value);
    }
    ["translation", "metadata", "result", "data", "output"]
        .into_iter()
        .find_map(|wrapper| {
            value
                .get(wrapper)
                .filter(|value| value.get(required_field).is_some())
                .cloned()
        })
        .ok_or_else(AiError::unreadable_response)
}

pub fn spawn_request(database: Database, request_id: String) {
    tokio::spawn(async move {
        let request = match database.ai_request(&request_id) {
            Ok(Some(request)) => request,
            Ok(None) => return,
            Err(error) => {
                eprintln!("Docs could not load AI request {request_id}: {error}");
                return;
            }
        };
        let result = process_ai_request_with_retry(&database, &request).await;
        let completion = match result {
            Ok(completed) => database.complete_ai_request(
                &request.id,
                &completed.summary,
                completed.openai_lb_request_id.as_deref(),
            ),
            Err(failure) => database.fail_ai_request(
                &request.id,
                &failure.message,
                failure.openai_lb_request_id.as_deref(),
            ),
        };
        if let Err(error) = completion {
            eprintln!("Docs could not record AI request completion: {error}");
        }
    });
}

async fn process_ai_request_with_retry(
    database: &Database,
    request: &AiRequest,
) -> Result<AiRequestCompletion, AiRequestFailure> {
    const MAX_ATTEMPTS: usize = 3;

    for attempt in 1..=MAX_ATTEMPTS {
        match process_ai_request(database, request).await {
            Ok(completion) => return Ok(completion),
            Err(failure) if attempt < MAX_ATTEMPTS && is_retryable_failure(&failure.message) => {
                let delay_seconds = 5 * attempt as u64;
                eprintln!(
                    "Docs retrying AI request {} after transient failure (attempt {attempt}/{MAX_ATTEMPTS}): {}",
                    request.id, failure.message
                );
                tokio::time::sleep(Duration::from_secs(delay_seconds)).await;
            }
            Err(failure) => return Err(failure),
        }
    }

    unreachable!("the bounded AI request retry loop always returns")
}

fn is_retryable_failure(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    [
        "could not be reached",
        "overloaded",
        "rate limit",
        "rate_limit",
        "too many requests",
        "try again later",
        "temporarily unavailable",
        "service unavailable",
        "status 408",
        "status 429",
        "status 500",
        "status 502",
        "status 503",
        "status 504",
    ]
    .into_iter()
    .any(|marker| message.contains(marker))
}

async fn process_ai_request(
    database: &Database,
    request: &AiRequest,
) -> Result<AiRequestCompletion, AiRequestFailure> {
    let document = database
        .published_document_detail(&request.document_id, &request.source_revision_id)
        .map_err(AiRequestFailure::without_request_id)?;
    let Some(document) = document else {
        return Ok(AiRequestCompletion {
            summary: "Superseded by a newer published revision".to_owned(),
            openai_lb_request_id: None,
        });
    };
    let credentials = database
        .user_ai_credentials(&document.document.owner_id)
        .map_err(AiRequestFailure::without_request_id)?
        .ok_or_else(|| {
            AiRequestFailure::without_request_id(
                "Document owner has not configured a Norm API token",
            )
        })?;
    match request.task.as_str() {
        "metadata" => {
            let extracted = extract_document_metadata(&credentials, &document)
                .await
                .map_err(AiRequestFailure::from)?;
            let metadata = extracted.value.metadata;
            let source_language = database
                .apply_published_metadata(
                    &request.document_id,
                    &request.source_revision_id,
                    &metadata,
                    &extracted.value.inferred_language,
                )
                .map_err(|error| {
                    AiRequestFailure::with_request_id(error, extracted.openai_lb_request_id.clone())
                })?;
            let Some(source_language) = source_language else {
                return Ok(AiRequestCompletion {
                    summary: "Superseded by a newer published revision".to_owned(),
                    openai_lb_request_id: extracted.openai_lb_request_id,
                });
            };
            database
                .store_published_metadata(
                    &request.document_id,
                    &request.source_revision_id,
                    &source_language,
                    &metadata,
                )
                .map_err(|error| {
                    AiRequestFailure::with_request_id(error, extracted.openai_lb_request_id.clone())
                })?;
            let followups = database
                .start_translations_missing_metadata(
                    &request.document_id,
                    &request.source_revision_id,
                )
                .map_err(|error| {
                    AiRequestFailure::with_request_id(error, extracted.openai_lb_request_id.clone())
                })?;
            for followup_id in followups {
                spawn_request(database.clone(), followup_id);
            }
            Ok(AiRequestCompletion {
                summary: format!(
                    "Metadata extracted; published source language is {source_language}"
                ),
                openai_lb_request_id: extracted.openai_lb_request_id,
            })
        }
        "translate" => {
            if document.document.source_language == "und" {
                return Err(AiRequestFailure::without_request_id(
                    "the source language is still being inferred",
                ));
            }
            let metadata = database
                .published_source_metadata(
                    &request.document_id,
                    &request.source_revision_id,
                    &document.document.source_language,
                )
                .map_err(AiRequestFailure::without_request_id)?
                .ok_or_else(|| {
                    AiRequestFailure::without_request_id("source metadata is still being extracted")
                })?;
            let translation = translate_document(
                &credentials,
                &document,
                &document.document.source_language,
                &request.target_language,
                &metadata,
            )
            .await
            .map_err(AiRequestFailure::from)?;
            if translation.value.metadata.is_empty()
                || translation.value.metadata.inferred_lang != request.target_language
            {
                return Err(AiRequestFailure::with_request_id(
                    "the translation response did not include metadata for the requested language",
                    translation.openai_lb_request_id,
                ));
            }
            let stored = database
                .store_published_translation(
                    &request.document_id,
                    &request.source_revision_id,
                    &request.target_language,
                    &translation.value.title,
                    &translation.value.content,
                    &translation.value.metadata,
                )
                .map_err(|error| {
                    AiRequestFailure::with_request_id(
                        error,
                        translation.openai_lb_request_id.clone(),
                    )
                })?;
            Ok(AiRequestCompletion {
                summary: if stored {
                    format!("Translated Markdown to {}", request.target_language)
                } else {
                    "Superseded by a newer published revision".to_owned()
                },
                openai_lb_request_id: translation.openai_lb_request_id,
            })
        }
        _ => Err(AiRequestFailure::without_request_id(
            "unsupported AI request task",
        )),
    }
}

fn translation_from_output(
    output: &str,
    _document_kind: &str,
) -> Result<DocumentTranslation, AiError> {
    let value = structured_output_value(output, "title")?;
    let translation: TranslationOutput =
        serde_json::from_value(value).map_err(|_| AiError::Rejected {
            message: format!(
                "translation response was not accepted ({} bytes): {}",
                output.len(),
                response_preview(output)
            ),
            openai_lb_request_id: None,
        })?;
    if translation.title.trim().is_empty()
        || translation.content.trim().is_empty()
        || translation.metadata.is_empty()
    {
        return Err(AiError::Rejected {
            message: format!(
                "translation response missing required fields (title_bytes={}, content_bytes={}, metadata_empty={}): {}",
                translation.title.len(),
                translation.content.len(),
                translation.metadata.is_empty(),
                response_preview(output)
            ),
            openai_lb_request_id: None,
        });
    }
    Ok(DocumentTranslation {
        title: translation.title,
        content: translation.content,
        metadata: translation.metadata,
    })
}

fn metadata_from_output(output: &str) -> Result<DocumentMetadata, AiError> {
    let value = structured_output_value(output, "inferred_lang")?;
    let output: MetadataOutput =
        serde_json::from_value(value).map_err(|_| AiError::unreadable_response())?;
    let inferred_language = normalize_language_tag(&output.inferred_lang)
        .filter(|language| language != "und")
        .ok_or_else(AiError::unreadable_response)?;
    let metadata = PublishedMetadata {
        description: output.description,
        summary: output.summary,
        short_summary: output.short_summary,
        tags: output.tags,
        inferred_date: output.inferred_date,
        inferred_lang: inferred_language.clone(),
        key_points: output.key_points,
        audience: output.audience,
    };
    if metadata.is_empty() {
        return Err(AiError::unreadable_response());
    }
    Ok(DocumentMetadata {
        metadata,
        inferred_language,
    })
}

fn metadata_instructions() -> String {
    "You are Docs' editorial metadata assistant. Extract structured metadata from Markdown without inventing facts, sources, or dates. Return JSON only with these fields: description (one sentence, at most 100 characters when practical), summary (one paragraph), short_summary (2-3 sentences for an article list or RSS description), tags (3-8 concise strings), inferred_date (YYYY-MM-DD or an empty string), inferred_lang (the document's original language as a canonical BCP 47 tag such as zh-CN, en-US, ja-JP, or es-ES), key_points (3-5 concise strings), and audience (a short description). Preserve the author's title; do not generate or change it. Summary is part of this metadata extraction; do not create a separate summary artifact.".to_owned()
}

fn metadata_input(document: &DocumentDetail) -> String {
    format!(
        "Document title:\n{}\n\nDocument Markdown:\n{}",
        document.document.title, document.revision.content
    )
}

fn translation_instructions(source_language: &str, target_language: &str) -> String {
    format!(
        "You are Docs' Markdown translation assistant. Translate the title, complete GitHub Flavored Markdown document, and editorial metadata from {source_language} into {target_language}. Preserve every Markdown structure and all factual meaning: headings, links and their URLs, code blocks, inline code, formulas, images, task lists, tables, HTML, and frontmatter. For Mermaid fenced code blocks, preserve valid Mermaid syntax, identifiers, directives, relationships, and edge operators; translate only reader-facing labels, titles, and subgraph labels. Do not leave Mermaid labels in the source language. Do not change non-text elements or code. Translate description, summary, short_summary, tags, key_points, and audience. Preserve inferred_date and set metadata.inferred_lang to {target_language}. Use fluent, idiomatic language for a reader familiar with the subject. Return only a JSON object with string fields title and content and an object field metadata."
    )
}

async fn request_output(
    credentials: &AiCredentials,
    model: &str,
    instructions: &str,
    input: &str,
) -> Result<AiResponse<String>, AiError> {
    let endpoint = format!("{NORM_BASE_URL}/responses");
    let model = effective_text_model(model);
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(10 * 60))
        .build()?;
    let response = client
        .post(endpoint)
        .bearer_auth(&credentials.api_key)
        .json(&request_body(&model, instructions, input))
        .send()
        .await?;
    let openai_lb_request_id = openai_lb_request_id(response.headers());
    if !response.status().is_success() {
        return Err(AiError::Rejected {
            message: response.text().await?,
            openai_lb_request_id,
        });
    }
    let body = response.text().await?;
    let value = output_text_from_sse(&body).ok_or_else(|| AiError::Rejected {
        message: response_error_message(&body).unwrap_or_else(|| {
            format!(
                "Norm response contained no text output events: {}",
                sse_event_types(&body)
            )
        }),
        openai_lb_request_id: openai_lb_request_id.clone(),
    })?;
    Ok(AiResponse {
        value,
        openai_lb_request_id,
    })
}

fn openai_lb_request_id(headers: &HeaderMap) -> Option<String> {
    headers
        .get("x-norm-request-id")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn request_body(model: &str, instructions: &str, input: &str) -> serde_json::Value {
    json!({
        "model": model,
        "instructions": instructions,
        "stream": true,
        "input": [{
            "role": "user",
            "content": [{
                "type": "input_text",
                "text": input
            }]
        }]
    })
}

fn output_text_from_sse(sse: &str) -> Option<String> {
    let events = sse
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .filter_map(|data| serde_json::from_str::<Value>(data.trim()).ok())
        .collect::<Vec<_>>();
    let output = events
        .iter()
        .filter_map(|event| {
            (event.get("type").and_then(Value::as_str) == Some("response.output_text.done"))
                .then(|| event.get("text").and_then(Value::as_str))
                .flatten()
        })
        .collect::<String>();
    if !output.trim().is_empty() {
        return Some(output);
    }
    let output = events
        .iter()
        .filter_map(|event| {
            (event.get("type").and_then(Value::as_str) == Some("response.output_item.done"))
                .then(|| event.get("item"))
                .flatten()
                .and_then(output_text_from_item)
        })
        .collect::<String>();
    if !output.trim().is_empty() {
        return Some(output);
    }
    let output = events
        .iter()
        .filter_map(|event| {
            (event.get("type").and_then(Value::as_str) == Some("response.completed"))
                .then(|| event.get("response"))
                .flatten()
                .and_then(|response| response.get("output"))
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(output_text_from_item)
                        .collect::<String>()
                })
        })
        .collect::<String>();
    (!output.trim().is_empty()).then_some(output)
}

fn output_text_from_item(item: &Value) -> Option<String> {
    item.get("content")
        .and_then(Value::as_array)
        .map(|content| {
            content
                .iter()
                .filter(|part| part.get("type").and_then(Value::as_str) == Some("output_text"))
                .filter_map(|part| part.get("text").and_then(Value::as_str))
                .collect::<String>()
        })
        .filter(|output| !output.trim().is_empty())
}

fn response_error_message(sse: &str) -> Option<String> {
    sse.lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .filter_map(|data| serde_json::from_str::<Value>(data.trim()).ok())
        .filter_map(|event| {
            [
                event.pointer("/error/message"),
                event.pointer("/response/error/message"),
                event.get("message"),
            ]
            .into_iter()
            .flatten()
            .find_map(Value::as_str)
            .map(str::to_owned)
        })
        .find(|message| !message.trim().is_empty())
}

fn sse_event_types(sse: &str) -> String {
    let mut kinds = BTreeSet::new();
    for data in sse.lines().filter_map(|line| line.strip_prefix("data:")) {
        if let Ok(value) = serde_json::from_str::<Value>(data.trim())
            && let Some(kind) = value.get("type").and_then(Value::as_str)
        {
            kinds.insert(kind.to_owned());
        }
    }
    if kinds.is_empty() {
        "none".to_owned()
    } else {
        kinds.into_iter().collect::<Vec<_>>().join(",")
    }
}

fn system_prompt(task: &AiTask) -> String {
    match task {
        AiTask::Metadata => "You are Docs' editorial metadata assistant. Return valid JSON only with description, summary, short_summary, tags, inferred_date, inferred_lang, key_points, and audience. Preserve the author's factual claims and do not invent sources.".to_owned(),
        AiTask::DetectLanguage => "You are Docs' language detector. Read the document title and Markdown, then return only its original language as a canonical BCP 47 tag such as zh-CN, en-US, ja-JP, or es-ES. Do not add explanation, punctuation, or Markdown. If the language cannot be determined, return und.".to_owned(),
        AiTask::Polish => "You are Docs' Markdown editing assistant. Polish the complete document for clarity, flow, precision, and concise professional tone while preserving the author's facts, intent, and voice. Return only the revised GitHub Flavored Markdown. Preserve every Markdown structure and meaning: headings, links and URLs, inline code, code blocks, Mermaid syntax, images, task lists, tables, HTML, frontmatter, and formulas. Do not add sources, claims, or editorial commentary.".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use reqwest::header::{HeaderMap, HeaderValue};
    use serde_json::json;

    use super::{
        AiTask, is_retryable_failure, metadata_from_output, openai_lb_request_id,
        output_text_from_sse, request_body, response_error_message, structured_output_value,
        system_prompt, translation_from_output, translation_instructions,
    };

    #[test]
    fn sends_responses_input_as_message_items() {
        assert_eq!(
            request_body("gpt-5.6-luna", "follow the context", "# Document"),
            json!({
                "model": "gpt-5.6-luna",
                "instructions": "follow the context",
                "stream": true,
                "input": [{
                    "role": "user",
                    "content": [{
                        "type": "input_text",
                        "text": "# Document"
                    }]
                }]
            })
        );
    }

    #[test]
    fn retries_transient_upstream_failures_only() {
        assert!(is_retryable_failure(
            "the configured AI service rejected the request: Our servers are currently overloaded"
        ));
        assert!(is_retryable_failure(
            "the configured AI service could not be reached"
        ));
        assert!(!is_retryable_failure(
            "the configured AI service returned an unreadable response"
        ));
        assert!(!is_retryable_failure(
            "source metadata is still being extracted"
        ));
    }

    #[test]
    fn extracts_norm_request_id_from_response_headers() {
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-openai-lb-request-id",
            HeaderValue::from_static("legacy-ignored"),
        );
        assert_eq!(openai_lb_request_id(&headers), None);
        headers.insert(
            "x-norm-request-id",
            HeaderValue::from_static("norm-req-123"),
        );
        assert_eq!(
            openai_lb_request_id(&headers).as_deref(),
            Some("norm-req-123")
        );
    }

    #[test]
    fn extracts_output_text_done_events_in_order() {
        let sse = concat!(
            "event: response.output_text.delta\n",
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"ignored\"}\n\n",
            "event: response.output_text.done\n",
            "data: {\"type\":\"response.output_text.done\",\"text\":\"first \"}\n\n",
            "data: {\"type\":\"response.output_text.done\",\"text\":\"second\"}\n\n",
            "data: {\"type\":\"response.completed\"}\n\n"
        );

        assert_eq!(output_text_from_sse(sse).as_deref(), Some("first second"));
    }

    #[test]
    fn rejects_sse_without_output_text_done_events() {
        let sse = concat!(
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"partial\"}\n\n",
            "data: {\"type\":\"response.completed\"}\n\n"
        );

        assert_eq!(output_text_from_sse(sse), None);
    }

    #[test]
    fn extracts_response_failure_messages() {
        let sse = "data: {\"type\":\"response.failed\",\"response\":{\"error\":{\"message\":\"context limit\"}}}\n\n";

        assert_eq!(
            response_error_message(sse).as_deref(),
            Some("context limit")
        );
    }

    #[test]
    fn extracts_output_text_from_output_item_events_when_done_text_is_missing() {
        let sse = concat!(
            "data: {\"type\":\"response.output_item.done\",\"item\":{\"type\":\"message\",\"content\":[{\"type\":\"output_text\",\"text\":\"fallback\"}]}}\n\n",
            "data: {\"type\":\"response.completed\"}\n\n"
        );

        assert_eq!(output_text_from_sse(sse).as_deref(), Some("fallback"));
    }

    #[test]
    fn extracts_output_text_from_completed_response_when_item_events_are_missing() {
        let sse = "data: {\"type\":\"response.completed\",\"response\":{\"output\":[{\"type\":\"message\",\"content\":[{\"type\":\"output_text\",\"text\":\"completed\"}]}]}}\n\n";

        assert_eq!(output_text_from_sse(sse).as_deref(), Some("completed"));
    }

    #[test]
    fn requires_a_complete_structured_translation() {
        let translation = translation_from_output(
            r##"{"title":"Translated title","content":"# Translated\n\n- [x] Done","metadata":{"description":"Translated description","summary":"Translated summary","short_summary":"Translated short summary","tags":["Docs"],"inferred_date":"","inferred_lang":"en-US","key_points":["Done"],"audience":"Readers"}}"##,
            "article",
        )
        .unwrap();
        assert_eq!(translation.title, "Translated title");
        assert_eq!(translation.content, "# Translated\n\n- [x] Done");
        assert_eq!(translation.metadata.description, "Translated description");
        assert!(
            translation_from_output(r#"{"title":"Only a title","content":""}"#, "article").is_err()
        );
        assert!(
            translation_from_output(
                r##"{"title":"No metadata","content":"# Content","metadata":{"inferred_lang":"en-US"}}"##,
                "article"
            )
            .is_err()
        );
        assert!(translation_from_output("not JSON", "article").is_err());
    }

    #[test]
    fn accepts_fenced_and_wrapped_structured_outputs() {
        let translation = translation_from_output(
            r##"```json
{"translation":{"title":"Translated title","content":"# Translated","metadata":{"inferred_lang":"en-US","description":"Translated"}}}
```"##,
            "article",
        )
        .unwrap();
        assert_eq!(translation.title, "Translated title");
        let metadata = metadata_from_output(
            r##"```json
{"metadata":{"inferred_lang":"ja-jp","description":"A summary"}}
```"##,
        )
        .unwrap();
        assert_eq!(metadata.inferred_language, "ja-JP");
        assert_eq!(
            structured_output_value(r##"{"result":{"inferred_lang":"en-US"}}"##, "inferred_lang")
                .unwrap()["inferred_lang"],
            "en-US"
        );
    }

    #[test]
    fn accepts_json_surrounded_by_prose() {
        let translation = translation_from_output(
            "Here is the requested JSON:\n```json\n{\"title\":\"Title\",\"content\":\"# Content\",\"metadata\":{\"inferred_lang\":\"en-US\",\"summary\":\"Summary\"}}\n```\n",
            "article",
        )
        .unwrap();
        assert_eq!(translation.title, "Title");
    }

    #[test]
    fn keeps_mermaid_syntax_and_translates_reader_facing_labels() {
        let instructions = translation_instructions("zh-CN", "en-US");
        assert!(instructions.contains(
            "preserve valid Mermaid syntax, identifiers, directives, relationships, and edge operators"
        ));
        assert!(
            instructions
                .contains("translate only reader-facing labels, titles, and subgraph labels")
        );
        assert!(instructions.contains("Do not leave Mermaid labels in the source language"));
    }

    #[test]
    fn polish_task_returns_a_markdown_preserving_instruction() {
        let prompt = system_prompt(&AiTask::Polish);
        assert_eq!(AiTask::Polish.as_str(), "polish");
        assert!(prompt.contains("Return only the revised GitHub Flavored Markdown"));
        assert!(prompt.contains("Mermaid syntax"));
    }

    #[test]
    fn requires_structured_metadata_with_a_canonical_original_language() {
        let metadata = metadata_from_output(
            r###"{"description":"A summary","inferred_lang":"ja-jp","tags":["Docs"]}"###,
        )
        .unwrap();
        assert_eq!(metadata.inferred_language, "ja-JP");
        assert_eq!(metadata.metadata.description, "A summary");
        assert_eq!(metadata.metadata.tags, vec!["Docs"]);
        assert!(metadata_from_output(r#"{"inferred_lang":"ja-JP"}"#).is_err());
        assert!(metadata_from_output(r#"{"description":"No language"}"#).is_err());
        assert!(metadata_from_output(r#"{"inferred_lang":"Japanese"}"#).is_err());
    }

    #[test]
    fn validates_and_parses_image_generation_payloads() {
        use super::{
            DEFAULT_IMAGE_MODEL, effective_image_model, normalize_image_prompt,
            normalize_image_quality, normalize_image_size, parse_image_generation_response,
        };
        use base64::Engine;
        assert_eq!(effective_image_model(""), DEFAULT_IMAGE_MODEL);
        assert_eq!(effective_image_model("  gpt-image-2 "), "gpt-image-2");
        assert_eq!(normalize_image_size(None).unwrap(), "1536x1024");
        assert_eq!(
            normalize_image_size(Some("1024x1536")).unwrap(),
            "1024x1536"
        );
        assert!(normalize_image_size(Some("123x456")).is_err());
        assert_eq!(normalize_image_quality(None).unwrap(), "medium");
        assert_eq!(normalize_image_quality(Some("low")).unwrap(), "low");
        assert!(normalize_image_quality(Some("best")).is_err());
        assert!(normalize_image_prompt(" ").is_err());

        let png = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        let encoded = base64::engine::general_purpose::STANDARD.encode(png);
        let payload = json!({
            "data": [{
                "b64_json": encoded,
                "revised_prompt": "Minimal editorial diagram"
            }]
        })
        .to_string();
        let (bytes, revised) = parse_image_generation_response(&payload).unwrap();
        assert_eq!(bytes, png);
        assert_eq!(revised.as_deref(), Some("Minimal editorial diagram"));
    }

    #[test]
    fn splits_norm_models_by_market_and_catalog_kinds() {
        use std::collections::HashMap;
        let mut market = HashMap::new();
        market.insert("deepseek-v4.1-flash".to_owned(), "chat".to_owned());
        market.insert("gpt-image-2.6-flare".to_owned(), "image".to_owned());
        market.insert("deepseek-tts".to_owned(), "audio".to_owned());
        let catalog = vec![
            ("claude-sonnet".to_owned(), "chat".to_owned()),
            ("gpt-image".to_owned(), "image".to_owned()),
            ("gemini-embedding".to_owned(), "embedding".to_owned()),
        ];
        let ids = vec![
            "deepseek-v4.1-flash".to_owned(),
            "claude-sonnet-5.5".to_owned(),
            "gpt-image-2.6-flare".to_owned(),
            "gpt-image-1.5".to_owned(),
            "deepseek-tts".to_owned(),
            "gemini-embedding-2".to_owned(),
        ];
        let (text, image) = super::split_norm_models(&ids, &market, &catalog);
        assert_eq!(text, vec!["deepseek-v4.1-flash", "claude-sonnet-5.5"]);
        assert_eq!(image, vec!["gpt-image-2.6-flare", "gpt-image-1.5"]);
    }

    #[test]
    fn builds_and_parses_suggested_illustration_prompts() {
        use super::{build_image_prompt_context, parse_suggested_image_prompt};

        assert!(build_image_prompt_context("  ", "", "\n").is_err());
        let ctx = build_image_prompt_context("Consensus", "Before paragraph.", "After paragraph.")
            .unwrap();
        assert!(ctx.contains("Consensus"));
        assert!(ctx.contains("Before paragraph."));
        assert!(ctx.contains("[[INSERT_ILLUSTRATION_HERE]]"));
        assert!(ctx.contains("After paragraph."));

        let long_before = format!("{}MIDDLE{}", "A".repeat(3_000), "B".repeat(9_000));
        let truncated = build_image_prompt_context("Long", &long_before, "").unwrap();
        assert!(truncated.contains("[...]"));
        assert!(truncated.contains(&"A".repeat(50)));
        assert!(truncated.contains(&"B".repeat(50)));

        let parsed = parse_suggested_image_prompt(
            r#"```json
{"prompt":"Clean editorial diagram showing two-phase commit","alt":"两阶段提交 [示意]","size":"1024x1024"}
```"#,
            "deepseek-v4.1-flash",
        )
        .unwrap();
        assert_eq!(
            parsed.prompt,
            "Clean editorial diagram showing two-phase commit"
        );
        assert_eq!(parsed.alt, "两阶段提交 示意");
        assert_eq!(parsed.size, "1024x1024");
        assert_eq!(parsed.model, "deepseek-v4.1-flash");

        let fallback = parse_suggested_image_prompt(
            r#"{"result":{"prompt":"Architecture schematic","size":"weird"}}"#,
            "deepseek-v4.1-flash",
        )
        .unwrap();
        assert_eq!(fallback.size, "1536x1024");
        assert!(parse_suggested_image_prompt(r#"{"prompt":"  "}"#, "m").is_err());
    }
}
