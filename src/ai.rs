use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::Duration;

use base64::Engine;
use chrono::NaiveDate;
use reqwest::header::HeaderMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

use crate::{
    db::{
        AiCredentials, AiRequest, DailyTimelineEntry, Database, DocumentDetail, MbtiAnalysis,
        NormModelList, PROFILE_SUMMARY_TASKS, PublishedArticle, PublishedMetadata, SchwartzValue,
        SummaryEvidence,
    },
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
    #[serde(default)]
    experience_summary: String,
    #[serde(default)]
    personality_analysis: String,
    #[serde(default)]
    mbti_analysis: MbtiAnalysis,
    #[serde(default)]
    schwartz_values: Vec<SchwartzValue>,
    #[serde(default)]
    unconscious_motivations: String,
    #[serde(default)]
    philosophical_references: String,
    #[serde(default)]
    daily_timeline: Vec<DailyTimelineEntry>,
}

enum ProfileSummaryPatch {
    Experience(String),
    Personality(String),
    Mbti(MbtiAnalysis),
    Schwartz(Vec<SchwartzValue>),
    Motivations(String),
    Philosophy(String),
    Timeline(Vec<DailyTimelineEntry>),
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
    published_articles: &[PublishedArticle],
) -> Result<AiResponse<DocumentMetadata>, AiError> {
    let instructions = metadata_instructions(&document.document.kind);
    let content = metadata_input(document, published_articles);
    let model = credentials.model_for("metadata");
    let output = request_output(credentials, &model, &instructions, &content).await?;
    let openai_lb_request_id = output.openai_lb_request_id;
    let value = metadata_from_output(&output.value, &document.document.kind)
        .map_err(|error| error.with_request_id(openai_lb_request_id.clone()))?;
    Ok(AiResponse {
        value,
        openai_lb_request_id,
    })
}

async fn extract_profile_summary(
    credentials: &AiCredentials,
    document: &DocumentDetail,
    published_articles: &[PublishedArticle],
    task: &str,
) -> Result<AiResponse<ProfileSummaryPatch>, AiError> {
    let instructions = profile_summary_instructions(task).ok_or(AiError::Response {
        openai_lb_request_id: None,
    })?;
    let input = metadata_input(document, published_articles);
    let model = credentials.model_for(task);
    let output = request_output(credentials, &model, &instructions, &input).await?;
    let openai_lb_request_id = output.openai_lb_request_id;
    let value = profile_summary_from_output_with_articles(&output.value, task, published_articles)
        .map_err(|error| match error {
            AiError::Response { .. } => AiError::Rejected {
                message: format!(
                    "profile summary {task} response was not accepted ({} bytes): {}",
                    output.value.len(),
                    response_preview(&output.value)
                ),
                openai_lb_request_id: openai_lb_request_id.clone(),
            },
            error => error.with_request_id(openai_lb_request_id.clone()),
        })?;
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

#[cfg(test)]
fn profile_summary_from_output(output: &str, task: &str) -> Result<ProfileSummaryPatch, AiError> {
    profile_summary_from_output_with_articles(output, task, &[])
}

fn profile_summary_from_output_with_articles(
    output: &str,
    task: &str,
    published_articles: &[PublishedArticle],
) -> Result<ProfileSummaryPatch, AiError> {
    let mut value = json_value_from_output(output)?;
    normalize_profile_summary_value(&mut value, published_articles);
    match task {
        "profile_experience"
        | "profile_personality"
        | "profile_motivations"
        | "profile_philosophy" => {
            let field = match task {
                "profile_experience" => "experience_summary",
                "profile_personality" => "personality_analysis",
                "profile_motivations" => "unconscious_motivations",
                _ => "philosophical_references",
            };
            let content = summary_string(&value, field).ok_or_else(AiError::unreadable_response)?;
            Ok(match task {
                "profile_experience" => ProfileSummaryPatch::Experience(content),
                "profile_personality" => ProfileSummaryPatch::Personality(content),
                "profile_motivations" => ProfileSummaryPatch::Motivations(content),
                _ => ProfileSummaryPatch::Philosophy(content),
            })
        }
        "profile_mbti" => {
            let analysis = parse_mbti_analysis(
                summary_value(&value, "mbti_analysis")
                    .or_else(|| summary_value(&value, "mbti"))
                    .or_else(|| (value.is_object()).then_some(&value))
                    .ok_or_else(AiError::unreadable_response)?,
            )?;
            if !valid_mbti_type(&analysis) || analysis.dimensions.len() != 4 {
                return Err(AiError::unreadable_response());
            }
            const AXES: [&str; 4] = ["I/E", "N/S", "T/F", "J/P"];
            if !analysis
                .dimensions
                .iter()
                .zip(AXES)
                .all(|(dimension, axis)| valid_mbti_dimension(dimension, axis))
            {
                return Err(AiError::unreadable_response());
            }
            Ok(ProfileSummaryPatch::Mbti(analysis))
        }
        "profile_schwartz" => {
            const VALUES: [&str; 10] = [
                "self_direction",
                "stimulation",
                "hedonism",
                "achievement",
                "power",
                "security",
                "conformity",
                "tradition",
                "benevolence",
                "universalism",
            ];
            let values = parse_schwartz_values(
                summary_value(&value, "schwartz_values")
                    .or_else(|| summary_value(&value, "values"))
                    .or_else(|| (value.is_array()).then_some(&value))
                    .ok_or_else(AiError::unreadable_response)?,
            )?;
            if !valid_schwartz_values(&values, &VALUES) {
                return Err(AiError::unreadable_response());
            }
            Ok(ProfileSummaryPatch::Schwartz(values))
        }
        "profile_timeline" => {
            let entries = parse_daily_timeline(
                summary_value(&value, "daily_timeline")
                    .or_else(|| summary_value(&value, "timeline"))
                    .or_else(|| summary_value(&value, "entries"))
                    .or_else(|| (value.is_array()).then_some(&value))
                    .ok_or_else(AiError::unreadable_response)?,
            )?;
            if !valid_daily_timeline(&entries) {
                return Err(AiError::unreadable_response());
            }
            Ok(ProfileSummaryPatch::Timeline(entries))
        }
        _ => Err(AiError::unreadable_response()),
    }
}

fn normalize_profile_summary_value(value: &mut Value, published_articles: &[PublishedArticle]) {
    let Some(object) = value.as_object_mut() else {
        return;
    };
    normalize_confidence(object, "confidence");
    if let Some(dimensions) = object
        .get_mut("mbti_analysis")
        .and_then(Value::as_object_mut)
    {
        normalize_confidence(dimensions, "confidence");
        if let Some(raw_dimensions) = dimensions.remove("dimensions") {
            dimensions.insert(
                "dimensions".to_owned(),
                normalize_mbti_dimensions(raw_dimensions, published_articles),
            );
        }
    }
    if let Some(values) = object.remove("schwartz_values") {
        object.insert(
            "schwartz_values".to_owned(),
            normalize_schwartz_values(values, published_articles),
        );
    }
    if let Some(entries) = object.remove("daily_timeline") {
        object.insert(
            "daily_timeline".to_owned(),
            normalize_daily_timeline(entries, published_articles),
        );
    }
}

fn normalize_mbti_dimensions(value: Value, published_articles: &[PublishedArticle]) -> Value {
    match value {
        Value::Array(mut items) => {
            for item in &mut items {
                normalize_mbti_dimension(item, published_articles, None);
            }
            Value::Array(items)
        }
        Value::Object(items) => {
            let mut items = items
                .into_iter()
                .map(|(axis, mut item)| {
                    normalize_mbti_dimension(&mut item, published_articles, Some(&axis));
                    item
                })
                .collect::<Vec<_>>();
            items.sort_by_key(|item| {
                item.get("axis")
                    .and_then(Value::as_str)
                    .map(mbti_axis_order)
                    .unwrap_or(usize::MAX)
            });
            Value::Array(items)
        }
        value => value,
    }
}

fn mbti_axis_order(axis: &str) -> usize {
    ["I/E", "N/S", "T/F", "J/P"]
        .into_iter()
        .position(|expected| expected == axis)
        .unwrap_or(usize::MAX)
}

fn normalize_mbti_dimension(
    value: &mut Value,
    published_articles: &[PublishedArticle],
    axis: Option<&str>,
) {
    let Some(item) = value.as_object_mut() else {
        return;
    };
    if !item.contains_key("axis") {
        if let Some(dimension) = item.remove("dimension") {
            item.insert("axis".to_owned(), dimension);
        } else if let Some(axis) = axis {
            item.insert("axis".to_owned(), Value::String(axis.to_owned()));
        }
    }
    normalize_confidence(item, "confidence");
    normalize_evidence(item, published_articles);
}

fn normalize_confidence(object: &mut serde_json::Map<String, Value>, field: &str) {
    let Some(value) = object.get(field).cloned() else {
        return;
    };
    let confidence = value
        .as_f64()
        .or_else(|| value.as_str().and_then(|text| text.parse::<f64>().ok()))
        .map(confidence_label);
    if let Some(confidence) = confidence {
        object.insert(field.to_owned(), Value::String(confidence.to_owned()));
    }
}

fn confidence_label(value: f64) -> &'static str {
    if value >= 0.8 {
        "high"
    } else if value >= 0.5 {
        "medium"
    } else if value > 0.0 {
        "low"
    } else {
        "undetermined"
    }
}

fn normalize_evidence(
    object: &mut serde_json::Map<String, Value>,
    published_articles: &[PublishedArticle],
) {
    let Some(items) = object.get_mut("evidence").and_then(Value::as_array_mut) else {
        return;
    };
    for item in items {
        let Some(item) = item.as_object_mut() else {
            continue;
        };
        if !item.contains_key("explanation")
            && let Some(observation) = item.remove("observation")
        {
            item.insert("explanation".to_owned(), observation);
        }
        if !item.contains_key("explanation")
            && let Some(reason) = item.remove("reason")
        {
            item.insert("explanation".to_owned(), reason);
        }
        if !item.contains_key("explanation")
            && let Some(quote) = item.get("quote").cloned()
        {
            item.insert("explanation".to_owned(), quote);
        }
        if !item.contains_key("article_title") {
            let title = item
                .get("article_url")
                .and_then(Value::as_str)
                .and_then(|url| url.strip_prefix("#/p/"))
                .and_then(|id| published_articles.iter().find(|article| article.id == id))
                .map(|article| article.title.clone())
                .unwrap_or_else(|| "Source article".to_owned());
            item.insert("article_title".to_owned(), Value::String(title));
        }
        if !item.contains_key("explanation") {
            item.insert(
                "explanation".to_owned(),
                Value::String("Source article evidence.".to_owned()),
            );
        }
    }
}

fn normalize_schwartz_values(value: Value, published_articles: &[PublishedArticle]) -> Value {
    match value {
        Value::Array(mut items) => {
            for item in &mut items {
                if let Some(item) = item.as_object_mut() {
                    normalize_evidence(item, published_articles);
                }
            }
            Value::Array(items)
        }
        Value::Object(values) => Value::Array(
            values
                .into_iter()
                .map(|(key, value)| {
                    let mut item = value.as_object().cloned().unwrap_or_default();
                    item.entry("key".to_owned())
                        .or_insert_with(|| Value::String(key));
                    normalize_evidence(&mut item, published_articles);
                    Value::Object(item)
                })
                .collect(),
        ),
        value => value,
    }
}

fn normalize_daily_timeline(value: Value, published_articles: &[PublishedArticle]) -> Value {
    let Value::Array(mut entries) = value else {
        return value;
    };
    for entry in &mut entries {
        if let Some(entry) = entry.as_object_mut() {
            if !entry.contains_key("summary")
                && let Some(description) = entry.remove("description")
            {
                entry.insert("summary".to_owned(), description);
            }
            if !entry.contains_key("summary")
                && let Some(sentence) = entry.remove("sentence")
            {
                entry.insert("summary".to_owned(), sentence);
            }
            if let Some(evidence) = entry.get("evidence").cloned()
                && !evidence.is_array()
            {
                entry.insert("evidence".to_owned(), Value::Array(vec![evidence]));
            }
            normalize_evidence(entry, published_articles);
        }
    }
    Value::Array(entries)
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

fn summary_value<'a>(value: &'a Value, field: &str) -> Option<&'a Value> {
    value
        .get(field)
        .or_else(|| {
            value
                .get("metadata")
                .and_then(|metadata| metadata.get(field))
        })
        .or_else(|| value.get("result").and_then(|result| result.get(field)))
        .or_else(|| value.get("data").and_then(|data| data.get(field)))
        .or_else(|| value.get("output").and_then(|output| output.get(field)))
}

fn summary_string(value: &Value, field: &str) -> Option<String> {
    summary_value(value, field)
        .and_then(markdown_from_value)
        .or_else(|| {
            value
                .get("content")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .or_else(|| value.as_str().map(str::to_owned))
}

fn markdown_from_value(value: &Value) -> Option<String> {
    if let Some(text) = value.as_str() {
        return Some(text.to_owned());
    }
    let object = value.as_object()?;
    for field in ["markdown", "text", "content", "summary", "description"] {
        if let Some(text) = object.get(field).and_then(Value::as_str) {
            return Some(text.to_owned());
        }
    }
    if let Some(interpretations) = object.get("interpretations").and_then(Value::as_array) {
        let markdown = interpretations
            .iter()
            .filter_map(|interpretation| {
                let object = interpretation.as_object()?;
                let title = object
                    .get("theme")
                    .or_else(|| object.get("title"))
                    .or_else(|| object.get("name"))
                    .and_then(Value::as_str)
                    .filter(|title| !title.trim().is_empty());
                let body = object
                    .get("interpretation")
                    .or_else(|| object.get("summary"))
                    .or_else(|| object.get("description"))
                    .or_else(|| object.get("text"))
                    .and_then(Value::as_str)
                    .filter(|body| !body.trim().is_empty());
                let mut section = match (title, body) {
                    (Some(title), Some(body)) => format!("### {title}\n\n{body}"),
                    (None, Some(body)) => body.to_owned(),
                    _ => return None,
                };
                if let Some(evidence) = object.get("evidence").and_then(Value::as_array) {
                    for item in evidence {
                        let Some(item) = item.as_object() else {
                            continue;
                        };
                        let Some(explanation) = item.get("explanation").and_then(Value::as_str)
                        else {
                            continue;
                        };
                        let title = item
                            .get("article_title")
                            .and_then(Value::as_str)
                            .unwrap_or("Source article");
                        let url = item
                            .get("article_url")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        section.push_str(&format!("\n\n- [{title}]({url})：{explanation}"));
                    }
                }
                Some(section)
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        if !markdown.trim().is_empty() {
            return Some(markdown);
        }
    }
    let mut sections = Vec::new();
    for field in [
        "disclaimer",
        "analysis",
        "rationale",
        "observations",
        "patterns",
        "traits",
        "writing_style",
        "communication_style",
    ] {
        if let Some(text) = object.get(field).and_then(Value::as_str)
            && !text.trim().is_empty()
        {
            sections.push(text.to_owned());
        }
    }
    if let Some(mbti) = object.get("mbti").and_then(Value::as_object) {
        let type_code = mbti
            .get("type")
            .or_else(|| mbti.get("type_code"))
            .and_then(Value::as_str);
        let confidence = mbti.get("confidence").and_then(Value::as_str);
        let rationale = mbti.get("rationale").and_then(Value::as_str);
        if type_code.is_some() || rationale.is_some() {
            let mut section = type_code
                .map(|type_code| format!("MBTI-style writing signal: {type_code}"))
                .unwrap_or_default();
            if let Some(confidence) = confidence {
                section.push_str(&format!(" ({confidence} confidence)"));
            }
            if let Some(rationale) = rationale {
                section.push_str(&format!("\n\n{rationale}"));
            }
            sections.push(section);
        }
    }
    if !sections.is_empty() {
        return Some(sections.join("\n\n"));
    }
    let sections = object
        .iter()
        .filter_map(|(field, value)| {
            let text = match value {
                Value::String(text) if !text.trim().is_empty() => Some(text.clone()),
                Value::Array(items) => {
                    let items = items
                        .iter()
                        .filter_map(markdown_from_value)
                        .map(|item| format!("- {item}"))
                        .collect::<Vec<_>>();
                    (!items.is_empty()).then(|| items.join("\n"))
                }
                _ => None,
            }?;
            Some(format!("### {}\n\n{text}", field.replace('_', " ")))
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    (!sections.trim().is_empty()).then_some(sections)
}

fn parse_mbti_analysis(value: &Value) -> Result<MbtiAnalysis, AiError> {
    if let Ok(analysis) = serde_json::from_value::<MbtiAnalysis>(value.clone()) {
        return Ok(analysis);
    }
    let Some(object) = value.as_object() else {
        return Err(AiError::unreadable_response());
    };
    let mut normalized = object.clone();
    if !normalized.contains_key("type_code") {
        for alias in ["type", "classification", "result"] {
            if let Some(type_code) = object.get(alias).and_then(Value::as_str) {
                normalized.insert("type_code".to_owned(), Value::String(type_code.to_owned()));
                break;
            }
        }
    }
    if !normalized.contains_key("dimensions")
        && let Some(dimensions) = object.get("dimension_analysis")
    {
        normalized.insert("dimensions".to_owned(), dimensions.clone());
    }
    let Some(dimensions) = normalized.get("dimensions") else {
        return Err(AiError::unreadable_response());
    };
    if let Some(dimensions) = dimensions.as_object() {
        let normalized_dimensions = dimensions
            .iter()
            .map(|(axis, dimension)| {
                let mut dimension = dimension.as_object().cloned().unwrap_or_default();
                dimension
                    .entry("axis".to_owned())
                    .or_insert_with(|| Value::String(axis.clone()));
                Value::Object(dimension)
            })
            .collect::<Vec<_>>();
        normalized.insert("dimensions".to_owned(), Value::Array(normalized_dimensions));
    }
    serde_json::from_value(Value::Object(normalized)).map_err(|_| AiError::unreadable_response())
}

fn parse_schwartz_values(value: &Value) -> Result<Vec<SchwartzValue>, AiError> {
    if let Ok(values) = serde_json::from_value::<Vec<SchwartzValue>>(value.clone()) {
        return Ok(values);
    }
    let Some(values) = value.as_array() else {
        return Err(AiError::unreadable_response());
    };
    let normalized = values
        .iter()
        .map(|value| {
            let mut object = value.as_object().cloned().unwrap_or_default();
            if !object.contains_key("key") {
                for alias in ["name", "value", "dimension"] {
                    if let Some(name) = value.get(alias) {
                        object.insert("key".to_owned(), name.clone());
                        break;
                    }
                }
            }
            for field in ["score", "rank"] {
                if let Some(number) = object.get(field).and_then(Value::as_str)
                    && let Ok(number) = number.parse::<u8>()
                {
                    object.insert(field.to_owned(), Value::from(number));
                }
            }
            Value::Object(object)
        })
        .collect::<Vec<_>>();
    serde_json::from_value(Value::Array(normalized)).map_err(|_| AiError::unreadable_response())
}

fn parse_daily_timeline(value: &Value) -> Result<Vec<DailyTimelineEntry>, AiError> {
    if let Ok(entries) = serde_json::from_value::<Vec<DailyTimelineEntry>>(value.clone()) {
        return Ok(entries);
    }
    let Some(object) = value.as_object() else {
        return Err(AiError::unreadable_response());
    };
    let entries = object
        .iter()
        .map(|(date, summary)| {
            let text = summary
                .as_str()
                .map(str::to_owned)
                .or_else(|| {
                    summary
                        .get("summary")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .unwrap_or_default();
            json!({"date": date, "summary": text, "evidence": []})
        })
        .collect::<Vec<_>>();
    serde_json::from_value(Value::Array(entries)).map_err(|_| AiError::unreadable_response())
}

fn apply_profile_summary_patch(
    metadata: &mut PublishedMetadata,
    patch: ProfileSummaryPatch,
) -> &'static str {
    match patch {
        ProfileSummaryPatch::Experience(content) => {
            metadata.experience_summary = content;
            "experience"
        }
        ProfileSummaryPatch::Personality(content) => {
            metadata.personality_analysis = content;
            "personality"
        }
        ProfileSummaryPatch::Mbti(analysis) => {
            metadata.mbti_analysis = analysis;
            "MBTI"
        }
        ProfileSummaryPatch::Schwartz(values) => {
            metadata.schwartz_values = values;
            "Schwartz values"
        }
        ProfileSummaryPatch::Motivations(content) => {
            metadata.unconscious_motivations = content;
            "unconscious motivations"
        }
        ProfileSummaryPatch::Philosophy(content) => {
            metadata.philosophical_references = content;
            "philosophical references"
        }
        ProfileSummaryPatch::Timeline(entries) => {
            metadata.daily_timeline = entries;
            "daily timeline"
        }
    }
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
        task if PROFILE_SUMMARY_TASKS.contains(&task) => {
            if document.document.kind != "profile" {
                return Err(AiRequestFailure::without_request_id(
                    "profile summary tasks require a profile document",
                ));
            }
            let published_articles = database
                .published_articles_for_author(&document.document.owner_id)
                .map_err(AiRequestFailure::without_request_id)?;
            if document.document.source_language == "und" {
                return Err(AiRequestFailure::without_request_id(
                    "profile metadata is still being extracted",
                ));
            }
            let extracted =
                extract_profile_summary(&credentials, &document, &published_articles, task)
                    .await
                    .map_err(AiRequestFailure::from)?;
            let Some(mut metadata) = database
                .published_source_metadata(
                    &request.document_id,
                    &request.source_revision_id,
                    &document.document.source_language,
                )
                .map_err(|error| {
                    AiRequestFailure::with_request_id(error, extracted.openai_lb_request_id.clone())
                })?
            else {
                return Err(AiRequestFailure::with_request_id(
                    "profile metadata is still being extracted",
                    extracted.openai_lb_request_id,
                ));
            };
            let summary_name = apply_profile_summary_patch(&mut metadata, extracted.value);
            let stored = database
                .apply_profile_summary(
                    &request.document_id,
                    &request.source_revision_id,
                    &document.document.source_language,
                    &metadata,
                )
                .map_err(|error| {
                    AiRequestFailure::with_request_id(error, extracted.openai_lb_request_id.clone())
                })?;
            if !stored {
                return Ok(AiRequestCompletion {
                    summary: "Superseded by a newer published revision".to_owned(),
                    openai_lb_request_id: extracted.openai_lb_request_id,
                });
            }
            let followups = database
                .invalidate_profile_translation_metadata(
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
                summary: format!("Updated {summary_name} profile summary"),
                openai_lb_request_id: extracted.openai_lb_request_id,
            })
        }
        "metadata" => {
            let published_articles = (document.document.kind == "profile")
                .then(|| database.published_articles_for_author(&document.document.owner_id))
                .transpose()
                .map_err(AiRequestFailure::without_request_id)?
                .unwrap_or_default();
            let extracted = extract_document_metadata(&credentials, &document, &published_articles)
                .await
                .map_err(AiRequestFailure::from)?;
            let mut metadata = extracted.value.metadata;
            if document.document.kind == "profile" {
                preserve_profile_summary_fields(&mut metadata, &document.document.metadata);
            }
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
            let followups = if document.document.kind == "profile" {
                database
                    .invalidate_profile_translation_metadata(
                        &request.document_id,
                        &request.source_revision_id,
                    )
                    .map_err(|error| {
                        AiRequestFailure::with_request_id(
                            error,
                            extracted.openai_lb_request_id.clone(),
                        )
                    })?
            } else {
                database
                    .start_translations_missing_metadata(
                        &request.document_id,
                        &request.source_revision_id,
                    )
                    .map_err(|error| {
                        AiRequestFailure::with_request_id(
                            error,
                            extracted.openai_lb_request_id.clone(),
                        )
                    })?
            };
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
    let translation: TranslationOutput = serde_json::from_value(value.clone())
        .or_else(|_| {
            let mut fallback = value;
            if let Some(metadata) = fallback.get_mut("metadata") {
                *metadata = metadata_only_value(metadata);
            }
            serde_json::from_value(fallback)
        })
        .map_err(|_| AiError::Rejected {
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

fn metadata_from_output(output: &str, _document_kind: &str) -> Result<DocumentMetadata, AiError> {
    let value = structured_output_value(output, "inferred_lang")?;
    let output: MetadataOutput = serde_json::from_value(value.clone())
        .or_else(|_| serde_json::from_value(metadata_only_value(&value)))
        .map_err(|_| AiError::unreadable_response())?;
    let inferred_language = output.inferred_lang;
    let inferred_language = normalize_language_tag(&inferred_language)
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
        experience_summary: output.experience_summary,
        personality_analysis: output.personality_analysis,
        mbti_analysis: output.mbti_analysis,
        schwartz_values: output.schwartz_values,
        unconscious_motivations: output.unconscious_motivations,
        philosophical_references: output.philosophical_references,
        daily_timeline: output.daily_timeline,
    };
    if metadata.is_empty() {
        return Err(AiError::unreadable_response());
    }
    Ok(DocumentMetadata {
        metadata,
        inferred_language,
    })
}

fn metadata_only_value(value: &Value) -> Value {
    let mut value = value.clone();
    if let Some(object) = value.as_object_mut() {
        for field in [
            "experience_summary",
            "personality_analysis",
            "mbti_analysis",
            "schwartz_values",
            "unconscious_motivations",
            "philosophical_references",
            "daily_timeline",
        ] {
            object.remove(field);
        }
    }
    value
}

// Profile summary fields are written only by the summary tasks the owner runs,
// so refreshing editorial metadata keeps the summaries that are already stored.
fn preserve_profile_summary_fields(metadata: &mut PublishedMetadata, current: &Value) {
    let current = serde_json::from_value::<PublishedMetadata>(current.clone()).unwrap_or_default();
    metadata.experience_summary = current.experience_summary;
    metadata.personality_analysis = current.personality_analysis;
    metadata.mbti_analysis = current.mbti_analysis;
    metadata.schwartz_values = current.schwartz_values;
    metadata.unconscious_motivations = current.unconscious_motivations;
    metadata.philosophical_references = current.philosophical_references;
    metadata.daily_timeline = current.daily_timeline;
}

fn valid_mbti_type(analysis: &MbtiAnalysis) -> bool {
    let type_code = analysis.type_code.as_bytes();
    valid_confidence(&analysis.confidence)
        && (analysis.type_code == "undetermined"
            || (type_code.len() == 4
                && matches!(type_code[0], b'I' | b'E')
                && matches!(type_code[1], b'N' | b'S')
                && matches!(type_code[2], b'T' | b'F')
                && matches!(type_code[3], b'J' | b'P')))
}

fn valid_mbti_dimension(dimension: &crate::db::MbtiDimension, axis: &str) -> bool {
    let preference_is_valid = dimension.preference == "undetermined"
        || axis
            .split('/')
            .any(|preference| preference == dimension.preference);
    dimension.axis == axis
        && preference_is_valid
        && valid_confidence(&dimension.confidence)
        && dimension.evidence.iter().all(valid_evidence)
}

fn valid_schwartz_values(values: &[SchwartzValue], expected_values: &[&str]) -> bool {
    let mut keys = BTreeSet::new();
    let mut ranks = BTreeSet::new();
    values.iter().all(|value| {
        keys.insert(value.key.as_str())
            && ranks.insert(value.rank)
            && value.rank > 0
            && value.rank <= expected_values.len() as u8
            && value.score <= 100
            && value.evidence.iter().all(valid_evidence)
    }) && keys.len() == expected_values.len()
        && expected_values.iter().all(|key| keys.contains(key))
        && ranks.len() == expected_values.len()
}

fn valid_daily_timeline(entries: &[DailyTimelineEntry]) -> bool {
    entries.iter().all(|entry| {
        NaiveDate::parse_from_str(&entry.date, "%Y-%m-%d").is_ok()
            && !entry.summary.trim().is_empty()
            && entry.evidence.iter().all(valid_evidence)
    })
}

fn valid_evidence(evidence: &SummaryEvidence) -> bool {
    evidence.article_url.starts_with("#/p/")
        && !evidence.article_title.trim().is_empty()
        && !evidence.explanation.trim().is_empty()
}

fn valid_confidence(confidence: &str) -> bool {
    matches!(confidence, "high" | "medium" | "low" | "undetermined")
}

fn metadata_instructions(document_kind: &str) -> String {
    let profile_instructions = (document_kind == "profile").then_some(
        "This is a personal profile document. The input includes the complete set of ordinary articles published by this author. The metadata task only extracts the common editorial fields (description, summary, short_summary, tags, inferred_date, inferred_lang, key_points, and audience). Return empty values for all profile summary fields: experience_summary, personality_analysis, mbti_analysis, schwartz_values, unconscious_motivations, philosophical_references, and daily_timeline. Those seven summaries are generated by independent tasks when the profile owner requests them, so do not combine them here. Do not invent facts, dates, sources, or links.",
    );
    format!(
        "You are Docs' editorial metadata assistant. Extract structured metadata from Markdown without inventing facts, sources, or dates. Return JSON only with these fields: description (one sentence, at most 100 characters when practical), summary (one paragraph), short_summary (2-3 sentences for an article list or RSS description), tags (3-8 concise strings), inferred_date (YYYY-MM-DD or an empty string), inferred_lang (the document's original language as a canonical BCP 47 tag such as zh-CN, en-US, ja-JP, or es-ES), key_points (3-5 concise strings), audience (a short description), experience_summary, personality_analysis, mbti_analysis, schwartz_values, unconscious_motivations, philosophical_references, and daily_timeline. For this metadata task, return empty values for all seven profile summary fields; independent profile summary tasks populate them later. Preserve the author's title; do not generate or change it. Summary is part of this metadata extraction; do not create a separate summary artifact. {}",
        profile_instructions.unwrap_or_default()
    )
}

fn profile_summary_instructions(task: &str) -> Option<String> {
    let output_shape = match task {
        "profile_experience" => {
            "experience_summary (concise GitHub Flavored Markdown in a factual resume format)"
        }
        "profile_personality" => {
            "personality_analysis (concise GitHub Flavored Markdown; begin with a non-clinical AI-reading disclaimer and describe only observable writing patterns)"
        }
        "profile_mbti" => {
            "mbti_analysis for observable writing-style preferences only (type_code, confidence, and exactly four dimensions in I/E, N/S, T/F, J/P order; every dimension includes preference, confidence, and evidence; this is not a claim about private personality or a diagnosis)"
        }
        "profile_schwartz" => {
            "schwartz_values (exactly ten values with keys self_direction, stimulation, hedonism, achievement, power, security, conformity, tradition, benevolence, universalism; each has score 0-100, unique rank 1-10, and evidence)"
        }
        "profile_motivations" => {
            "unconscious_motivations (concise GitHub Flavored Markdown with explicitly tentative, source-grounded interpretations; never infer trauma or mental-health conditions)"
        }
        "profile_philosophy" => {
            "philosophical_references (concise GitHub Flavored Markdown identifying expressed propositions and supported philosophical references with evidence links)"
        }
        "profile_timeline" => {
            "daily_timeline (zero or more entries; each has an explicit YYYY-MM-DD date, one sentence describing the day's action and result, and evidence; dates need not be ordered)"
        }
        _ => return None,
    };
    let constraints = match task {
        "profile_mbti" => {
            " Return only the compact JSON object, with at most one strongest evidence item per dimension."
        }
        "profile_schwartz" => {
            " Return only the compact JSON object, with at most one strongest evidence item per value."
        }
        "profile_timeline" => {
            " Return only the compact JSON object, with at most one concise entry per distinct source date and at most one evidence item per entry."
        }
        _ => " Return only the compact JSON object and keep Markdown concise.",
    };
    Some(format!(
        "You are Docs' independent editorial corpus-analysis assistant. Read the profile document and the complete set of the author's published ordinary articles supplied in the input. Generate only {output_shape}. Use only explicit facts from those sources; every evidence item must have article_title, article_url, and explanation, and article_url must exactly match a supplied #/p/... link. MBTI confidence fields must be one of high, medium, low, or undetermined. Return JSON only with exactly the requested field. An empty Markdown string or empty timeline is valid when the sources do not support a conclusion. Do not add a Markdown code fence or commentary.{constraints}"
    ))
}

fn metadata_input(document: &DocumentDetail, published_articles: &[PublishedArticle]) -> String {
    if document.document.kind != "profile" {
        return format!(
            "Document title:\n{}\n\nDocument Markdown:\n{}",
            document.document.title, document.revision.content
        );
    }
    let articles = if published_articles.is_empty() {
        "No ordinary published articles.".to_owned()
    } else {
        published_articles
            .iter()
            .enumerate()
            .map(|(index, article)| {
                format!(
                    "## Published article {}\nSource title: {}\nSource link: #/p/{}\nDocument date: {}\nPublic publication date: {}\n\nMarkdown:\n{}",
                    index + 1,
                    article.title,
                    article.id,
                    article.inferred_date,
                    article.published_date,
                    article.content
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    };
    format!(
        "Profile document title:\n{}\n\nProfile document Markdown:\n{}\n\nAll ordinary articles published by this author:\n{}",
        document.document.title, document.revision.content, articles
    )
}

fn translation_instructions(source_language: &str, target_language: &str) -> String {
    format!(
        "You are Docs' Markdown translation assistant. Translate the title, complete GitHub Flavored Markdown document, and editorial metadata from {source_language} into {target_language}. Preserve every Markdown structure and all factual meaning: headings, links and their URLs, code blocks, inline code, formulas, images, task lists, tables, HTML, and frontmatter. For Mermaid fenced code blocks, preserve valid Mermaid syntax, identifiers, directives, relationships, and edge operators; translate only reader-facing labels, titles, and subgraph labels. Do not leave Mermaid labels in the source language. Do not change non-text elements or code. Translate description, summary, short_summary, tags, key_points, audience, experience_summary, personality_analysis, unconscious_motivations, philosophical_references, the explanations and article titles inside mbti_analysis and schwartz_values, and the summaries and evidence inside daily_timeline. Preserve all type codes, MBTI axes, value keys, scores, ranks, ISO dates, and `#/p/...` evidence links exactly. Preserve inferred_date and set metadata.inferred_lang to {target_language}. Keep the non-clinical and tentative limitations in each profile summary. Use fluent, idiomatic language for a reader familiar with the subject. Return only a JSON object with string fields title and content and an object field metadata."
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
        AiTask::Metadata => "You are Docs' editorial metadata assistant. Return valid JSON only with description, summary, short_summary, tags, inferred_date, inferred_lang, key_points, audience, experience_summary, personality_analysis, mbti_analysis, schwartz_values, unconscious_motivations, philosophical_references, and daily_timeline. Preserve the author's factual claims and do not invent sources. Profile structured summaries are generated by independent tasks when the profile owner requests them; return empty profile summary fields here.".to_owned(),
        AiTask::DetectLanguage => "You are Docs' language detector. Read the document title and Markdown, then return only its original language as a canonical BCP 47 tag such as zh-CN, en-US, ja-JP, or es-ES. Do not add explanation, punctuation, or Markdown. If the language cannot be determined, return und.".to_owned(),
        AiTask::Polish => "You are Docs' Markdown editing assistant. Polish the complete document for clarity, flow, precision, and concise professional tone while preserving the author's facts, intent, and voice. Return only the revised GitHub Flavored Markdown. Preserve every Markdown structure and meaning: headings, links and URLs, inline code, code blocks, Mermaid syntax, images, task lists, tables, HTML, frontmatter, and formulas. Do not add sources, claims, or editorial commentary.".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use reqwest::header::{HeaderMap, HeaderValue};
    use serde_json::{Value, json};

    use super::{
        AiTask, ProfileSummaryPatch, is_retryable_failure, metadata_from_output,
        metadata_instructions, openai_lb_request_id, output_text_from_sse,
        preserve_profile_summary_fields, profile_summary_from_output,
        profile_summary_from_output_with_articles, profile_summary_instructions, request_body,
        response_error_message, structured_output_value, system_prompt, translation_from_output,
        translation_instructions,
    };
    use crate::db::{PublishedArticle, PublishedMetadata};

    fn complete_profile_metadata() -> Value {
        let evidence = json!({
            "article_title": "A source article",
            "article_url": "#/p/article-1",
            "explanation": "The article states the observation explicitly."
        });
        let values = [
            "self_direction",
            "stimulation",
            "hedonism",
            "achievement",
            "power",
            "security",
            "conformity",
            "tradition",
            "benevolence",
            "universalism",
        ]
        .into_iter()
        .enumerate()
        .map(|(index, key)| {
            json!({
                "key": key,
                "score": 100 - index * 10,
                "rank": index + 1,
                "evidence": [evidence.clone()]
            })
        })
        .collect::<Vec<_>>();
        json!({
            "description": "A profile",
            "summary": "A profile summary.",
            "short_summary": "A short profile summary.",
            "tags": ["Profile"],
            "inferred_date": "",
            "inferred_lang": "en-US",
            "key_points": ["A point"],
            "audience": "Readers",
            "experience_summary": "### Experience\n\n- Documented projects.",
            "personality_analysis": "### Writing patterns\n\n- Evidence-based writing.",
            "mbti_analysis": {
                "type_code": "INTJ",
                "confidence": "medium",
                "dimensions": [
                    {"axis": "I/E", "preference": "I", "confidence": "medium", "evidence": [evidence.clone()]},
                    {"axis": "N/S", "preference": "N", "confidence": "medium", "evidence": [evidence.clone()]},
                    {"axis": "T/F", "preference": "T", "confidence": "medium", "evidence": [evidence.clone()]},
                    {"axis": "J/P", "preference": "J", "confidence": "medium", "evidence": [evidence.clone()]}
                ]
            },
            "schwartz_values": values,
            "unconscious_motivations": "### Tentative motivation\n\n- A source-grounded interpretation.",
            "philosophical_references": "### Proposition\n\n- A source-grounded reference.",
            "daily_timeline": [{
                "date": "2026-01-01",
                "summary": "The author published a documented project result.",
                "evidence": [evidence]
            }]
        })
    }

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
            r##"{"title":"Translated title","content":"# Translated\n\n- [x] Done","metadata":{"description":"Translated description","summary":"Translated summary","short_summary":"Translated short summary","tags":["Docs"],"inferred_date":"","inferred_lang":"en-US","key_points":["Done"],"audience":"Readers","personality_analysis":"Writing patterns"}}"##,
            "article",
        )
        .unwrap();
        assert_eq!(translation.title, "Translated title");
        assert_eq!(translation.content, "# Translated\n\n- [x] Done");
        assert_eq!(
            translation.metadata.personality_analysis,
            "Writing patterns"
        );
        assert!(
            translation_from_output(r#"{"title":"Only a title","content":""}"#, "article").is_err()
        );
        assert!(translation_from_output(r##"{"title":"No metadata","content":"# Content","metadata":{"inferred_lang":"en-US"}}"##, "article").is_err());
        assert!(translation_from_output("not JSON", "article").is_err());
    }

    #[test]
    fn accepts_fenced_and_wrapped_structured_outputs() {
        let translation = translation_from_output(
            r##"```json
{"translation":{"title":"Translated title","content":"# Translated","metadata":{"inferred_lang":"en-US","description":"Translated","experience_summary":{"markdown":"Resume"},"personality_analysis":{"markdown":"Patterns"}}}}
```"##,
            "article",
        )
        .unwrap();
        assert_eq!(translation.title, "Translated title");
        let metadata = metadata_from_output(
            r##"```json
{"metadata":{"inferred_lang":"ja-jp","description":"A summary","experience_summary":{"markdown":"Resume"},"personality_analysis":{"markdown":"Patterns"},"mbti_analysis":{"type_code":"INTJ"},"schwartz_values":[{"key":"security"}],"unconscious_motivations":{"interpretations":[]},"philosophical_references":{"markdown":"References"},"daily_timeline":[{"date":"2026-01-01","summary":"A day"}]}}
```"##,
            "article",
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
        assert!(instructions.contains("preserve valid Mermaid syntax, identifiers, directives, relationships, and edge operators"));
        assert!(
            instructions
                .contains("translate only reader-facing labels, titles, and subgraph labels")
        );
        assert!(instructions.contains("Do not leave Mermaid labels in the source language"));
        assert!(instructions.contains("experience_summary"));
        assert!(instructions.contains("personality_analysis"));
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
            r###"{"description":"A summary","inferred_lang":"ja-jp","tags":["Docs"],"experience_summary":"Worked on Docs documentation.","personality_analysis":"## Writing patterns"}"###,
            "article",
        )
        .unwrap();
        assert_eq!(metadata.inferred_language, "ja-JP");
        assert_eq!(
            metadata.metadata.experience_summary,
            "Worked on Docs documentation."
        );
        assert_eq!(
            metadata.metadata.personality_analysis,
            "## Writing patterns"
        );
        assert!(metadata_from_output(r#"{"inferred_lang":"ja-JP"}"#, "article").is_err());
        assert!(metadata_from_output(r#"{"description":"No language"}"#, "article").is_err());
        assert!(metadata_from_output(r#"{"inferred_lang":"Japanese"}"#, "article").is_err());
    }

    #[test]
    fn profile_metadata_requires_all_article_summaries() {
        let instructions = metadata_instructions("profile");
        assert!(instructions.contains("complete set of ordinary articles"));
        assert!(instructions.contains("common editorial fields"));
        assert!(instructions.contains("personality_analysis"));
        assert!(instructions.contains("mbti_analysis"));
        assert!(instructions.contains("schwartz_values"));
        assert!(instructions.contains("daily_timeline"));
        assert!(instructions.contains("when the profile owner requests them"));
        assert!(metadata_instructions("article").contains("independent profile summary tasks"));
    }

    #[test]
    fn profile_metadata_can_be_completed_by_independent_tasks() {
        let output = complete_profile_metadata();
        let metadata = metadata_from_output(&output.to_string(), "profile").unwrap();
        assert_eq!(metadata.metadata.mbti_analysis.type_code, "INTJ");
        assert_eq!(metadata.metadata.mbti_analysis.dimensions.len(), 4);
        assert_eq!(metadata.metadata.schwartz_values.len(), 10);
        assert_eq!(metadata.metadata.daily_timeline[0].date, "2026-01-01");

        let mut malformed = complete_profile_metadata();
        malformed["schwartz_values"][0]["rank"] = json!(0);
        assert!(metadata_from_output(&malformed.to_string(), "profile").is_ok());
    }

    #[test]
    fn profile_metadata_refresh_keeps_stored_summaries() {
        let mut metadata = PublishedMetadata {
            description: "Fresh description".to_owned(),
            ..PublishedMetadata::default()
        };
        let current = json!({
            "description": "Old description",
            "experience_summary": "Kept experience",
            "personality_analysis": "Kept reading",
            "mbti_analysis": {"type_code": "INTJ"},
            "unconscious_motivations": "Kept motivations",
            "philosophical_references": "Kept references",
        });
        preserve_profile_summary_fields(&mut metadata, &current);
        assert_eq!(metadata.description, "Fresh description");
        assert_eq!(metadata.experience_summary, "Kept experience");
        assert_eq!(metadata.personality_analysis, "Kept reading");
        assert_eq!(metadata.mbti_analysis.type_code, "INTJ");
        assert_eq!(metadata.unconscious_motivations, "Kept motivations");
        assert_eq!(metadata.philosophical_references, "Kept references");
    }

    #[test]
    fn parses_independent_profile_summary_tasks() {
        let markdown = profile_summary_from_output(
            "{\"experience_summary\":\"### Experience\\n\\n- Built Docs.\"}",
            "profile_experience",
        )
        .unwrap();
        assert!(matches!(
            markdown,
            super::ProfileSummaryPatch::Experience(_)
        ));
        assert!(
            profile_summary_instructions("profile_mbti")
                .unwrap()
                .contains("mbti_analysis")
        );
        assert!(
            profile_summary_instructions("profile_timeline")
                .unwrap()
                .contains("daily_timeline")
        );
        assert!(
            profile_summary_from_output(
                "```json\n{\"experience_summary\":\"Built Docs.\"}\n```",
                "profile_experience"
            )
            .is_ok()
        );
        assert!(profile_summary_from_output("{}", "profile_mbti").is_err());
    }

    #[test]
    fn accepts_structured_markdown_profile_summaries() {
        let experience = profile_summary_from_output(
            r##"{"experience_summary":{"markdown":"# Experience"}}"##,
            "profile_experience",
        )
        .unwrap();
        assert!(matches!(
            experience,
            super::ProfileSummaryPatch::Experience(value) if value == "# Experience"
        ));
        let motivations = profile_summary_from_output(
            r##"{"unconscious_motivations":{"interpretations":[{"theme":"A theme","interpretation":"A tentative interpretation."}]}}"##,
            "profile_motivations",
        )
        .unwrap();
        assert!(matches!(
            motivations,
            super::ProfileSummaryPatch::Motivations(value)
                if value.contains("### A theme") && value.contains("A tentative interpretation.")
        ));
        let personality = profile_summary_from_output(
            r##"{"personality_analysis":{"disclaimer":"Non-clinical reading.","observable_patterns":["Systems-oriented writing."],"mbti":{"type":"INTJ","confidence":"low","rationale":"Systems-oriented writing."}}}"##,
            "profile_personality",
        )
        .unwrap();
        assert!(matches!(
            personality,
            super::ProfileSummaryPatch::Personality(value)
                if value.contains("Non-clinical reading.")
                    && value.contains("MBTI-style writing signal: INTJ")
        ));
        let mbti = profile_summary_from_output_with_articles(
            r##"{"mbti_analysis":{"type_code":"INTJ","confidence":"medium","dimensions":{"I/E":{"preference":"I","confidence":"medium","evidence":[{"article_url":"#/p/article-1","observation":"Observed pattern."}]},"N/S":{"preference":"N","confidence":"medium","evidence":[{"article_url":"#/p/article-1","observation":"Observed pattern."}]},"T/F":{"preference":"T","confidence":"medium","evidence":[{"article_url":"#/p/article-1","observation":"Observed pattern."}]},"J/P":{"preference":"J","confidence":"medium","evidence":[{"article_url":"#/p/article-1","observation":"Observed pattern."}]}}}}"##,
            "profile_mbti",
            &[PublishedArticle {
                id: "article-1".to_owned(),
                title: "Source article".to_owned(),
                content: String::new(),
                inferred_date: String::new(),
                published_date: String::new(),
            }],
        )
        .unwrap();
        assert!(matches!(
            mbti,
            super::ProfileSummaryPatch::Mbti(value)
                if value.dimensions.len() == 4 && value.dimensions[0].axis == "I/E"
        ));
    }

    #[test]
    fn normalizes_common_profile_response_aliases() {
        let output = json!({
            "mbti_analysis": {
                "type_code": "INTJ",
                "confidence": 0.76,
                "dimensions": [
                    {"dimension": "I/E", "preference": "I", "confidence": 0.62, "evidence": [{"article_url": "#/p/article-1", "observation": "Observed pattern."}]},
                    {"dimension": "N/S", "preference": "N", "confidence": 0.62, "evidence": [{"article_url": "#/p/article-1", "observation": "Observed pattern."}]},
                    {"dimension": "T/F", "preference": "T", "confidence": 0.62, "evidence": [{"article_url": "#/p/article-1", "observation": "Observed pattern."}]},
                    {"dimension": "J/P", "preference": "J", "confidence": 0.62, "evidence": [{"article_url": "#/p/article-1", "observation": "Observed pattern."}]}
                ]
            }
        });
        let articles = [PublishedArticle {
            id: "article-1".to_owned(),
            title: "Source article".to_owned(),
            content: String::new(),
            inferred_date: String::new(),
            published_date: String::new(),
        }];
        let patch = profile_summary_from_output_with_articles(
            &output.to_string(),
            "profile_mbti",
            &articles,
        )
        .unwrap();
        let ProfileSummaryPatch::Mbti(analysis) = patch else {
            panic!("expected MBTI patch");
        };
        assert_eq!(analysis.confidence, "medium");
        assert_eq!(analysis.dimensions[0].axis, "I/E");
        assert_eq!(
            analysis.dimensions[0].evidence[0].article_title,
            "Source article"
        );
        assert_eq!(
            analysis.dimensions[0].evidence[0].explanation,
            "Observed pattern."
        );
    }

    #[test]
    fn normalizes_schwartz_objects_and_sparse_timeline_evidence() {
        let output = json!({
            "schwartz_values": {
                "self_direction": {"score": 98, "rank": 1, "evidence": [{"article_url": "#/p/article-1", "reason": "Independent exploration."}]},
                "stimulation": {"score": 80, "rank": 2, "evidence": []},
                "hedonism": {"score": 70, "rank": 3, "evidence": []},
                "achievement": {"score": 60, "rank": 4, "evidence": []},
                "power": {"score": 50, "rank": 5, "evidence": []},
                "security": {"score": 40, "rank": 6, "evidence": []},
                "conformity": {"score": 30, "rank": 7, "evidence": []},
                "tradition": {"score": 20, "rank": 8, "evidence": []},
                "benevolence": {"score": 10, "rank": 9, "evidence": []},
                "universalism": {"score": 1, "rank": 10, "evidence": []}
            }
        });
        let articles = [PublishedArticle {
            id: "article-1".to_owned(),
            title: "Source article".to_owned(),
            content: String::new(),
            inferred_date: String::new(),
            published_date: String::new(),
        }];
        let patch = profile_summary_from_output_with_articles(
            &output.to_string(),
            "profile_schwartz",
            &articles,
        )
        .unwrap();
        let ProfileSummaryPatch::Schwartz(values) = patch else {
            panic!("expected Schwartz patch");
        };
        assert_eq!(values.len(), 10);
        let self_direction = values
            .iter()
            .find(|value| value.key == "self_direction")
            .unwrap();
        assert_eq!(self_direction.evidence[0].article_title, "Source article");
        assert_eq!(
            self_direction.evidence[0].explanation,
            "Independent exploration."
        );
    }

    #[test]
    fn normalizes_timeline_descriptions_and_object_evidence() {
        let output = json!({"daily_timeline": [{
            "date": "2025-08-10",
            "description": "提出交易框架。",
            "evidence": {"article_url": "#/p/article-1"}
        }]});
        let articles = [PublishedArticle {
            id: "article-1".to_owned(),
            title: "Source article".to_owned(),
            content: String::new(),
            inferred_date: String::new(),
            published_date: String::new(),
        }];
        let patch = profile_summary_from_output_with_articles(
            &output.to_string(),
            "profile_timeline",
            &articles,
        )
        .unwrap();
        let ProfileSummaryPatch::Timeline(entries) = patch else {
            panic!("expected timeline patch");
        };
        assert_eq!(entries[0].summary, "提出交易框架。");
        assert_eq!(entries[0].evidence[0].article_title, "Source article");
    }

    #[test]
    fn accepts_daily_timeline_entries_in_any_order() {
        let mut output = complete_profile_metadata();
        output["daily_timeline"] = json!([
            {"date": "2026-01-02", "summary": "Second day.", "evidence": []},
            {"date": "2026-01-01", "summary": "First day.", "evidence": []}
        ]);
        assert!(metadata_from_output(&output.to_string(), "profile").is_ok());
    }

    #[test]
    fn requires_translated_profile_summaries_to_keep_their_structure() {
        let translation = json!({
            "title": "Translated profile",
            "content": "# Profile",
            "metadata": complete_profile_metadata()
        });
        assert!(translation_from_output(&translation.to_string(), "profile").is_ok());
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
}
