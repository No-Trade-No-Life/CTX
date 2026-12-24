//! Direct Norm (`https://norm.ntnl.io/v1`) execution for per-user document AI tasks
//! (metadata extraction, language detection, Markdown polish, on-demand translation,
//! and illustration generation).

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use worker::wasm_bindgen::JsValue;
use worker::*;

use crate::db::Db;
use std::collections::{HashMap, HashSet};

use crate::models::{AiTaskModels, DocumentDetail, NormModelList, PublishedMetadata};

pub const NORM_ORIGIN: &str = "https://norm.ntnl.io";
pub const NORM_BASE_URL: &str = "https://norm.ntnl.io/v1";
pub const DEFAULT_TEXT_MODEL: &str = "deepseek-v4.1-flash";
pub const DEFAULT_IMAGE_MODEL: &str = "gpt-image-1.5";
pub const MAX_IMAGE_PROMPT_CHARS: usize = 4000;

pub fn effective_text_model(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        DEFAULT_TEXT_MODEL.to_owned()
    } else {
        trimmed.to_owned()
    }
}

pub fn effective_image_model(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        DEFAULT_IMAGE_MODEL.to_owned()
    } else {
        trimmed.to_owned()
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct AiConfig {
    pub model: String,
    pub image_model: String,
    #[serde(default)]
    pub task_models: AiTaskModels,
    pub api_key: String,
}

impl AiConfig {
    pub fn model_for(&self, scenario: &str) -> String {
        let override_model = match scenario {
            "metadata" => self.task_models.metadata.as_deref(),
            "translate" => self.task_models.translate.as_deref(),
            "polish" => self.task_models.polish.as_deref(),
            "detect_language" => self.task_models.detect_language.as_deref(),
            _ => None,
        };
        match override_model.map(str::trim).filter(|v| !v.is_empty()) {
            Some(model) => model.to_owned(),
            None => effective_text_model(&self.model),
        }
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiTask {
    Metadata,
    DetectLanguage,
    Polish,
}

impl AiTask {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "metadata" => Some(Self::Metadata),
            "detect_language" => Some(Self::DetectLanguage),
            "polish" => Some(Self::Polish),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Metadata => "metadata",
            Self::DetectLanguage => "detect_language",
            Self::Polish => "polish",
        }
    }
}

#[derive(Clone, Debug)]
pub struct AiRunOutput {
    pub output: String,
    pub proposed_content: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MetadataOutput {
    #[serde(default)]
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

#[derive(Debug, Deserialize, Serialize)]
struct TranslationOutput {
    title: String,
    content: String,
    #[serde(default)]
    metadata: PublishedMetadata,
}

pub struct AiOutcome {
    pub summary: String,
    pub request_id: Option<String>,
    pub metadata: Option<(String, PublishedMetadata)>,
    pub translation: Option<(String, String, String, PublishedMetadata)>,
}

#[derive(Debug)]
pub struct AiProcessError {
    pub message: String,
    pub request_id: Option<String>,
}

impl AiProcessError {
    fn without_id(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            request_id: None,
        }
    }

    fn with_id(message: impl Into<String>, request_id: Option<String>) -> Self {
        Self {
            message: message.into(),
            request_id,
        }
    }
}

struct CallOutput {
    text: String,
    request_id: Option<String>,
}

pub async fn test_config(config: &AiConfig) -> std::result::Result<Option<String>, String> {
    let model = config.model_for("general");
    let response = call(
        config,
        &model,
        "Respond with exactly the word OK.",
        "Configuration test.",
    )
    .await
    .map_err(|err| err.message)?;
    Ok(response.request_id)
}

async fn fetch_json(url: &str, bearer: Option<&str>) -> std::result::Result<Value, String> {
    let headers = Headers::new();
    if let Some(token) = bearer {
        headers
            .set("authorization", &format!("Bearer {token}"))
            .map_err(|e| e.to_string())?;
    }
    let mut init = RequestInit::new();
    init.with_method(Method::Get).with_headers(headers);
    let request = Request::new_with_init(url, &init).map_err(|e| e.to_string())?;
    let mut response = Fetch::Request(request)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = response.status_code();
    let text = response.text().await.map_err(|e| e.to_string())?;
    if !(200..300).contains(&status) {
        return Err(upstream_error_message(&text)
            .unwrap_or_else(|| format!("Norm returned HTTP {status}")));
    }
    serde_json::from_str(&text).map_err(|_| "Norm returned invalid JSON".to_owned())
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

pub async fn fetch_norm_models(
    api_key: Option<&str>,
) -> std::result::Result<NormModelList, String> {
    let mut market_kinds: HashMap<String, String> = HashMap::new();
    let mut market_ids: Vec<String> = Vec::new();
    if let Ok(market) = fetch_json(&format!("{NORM_ORIGIN}/api/v1/market"), None).await {
        if let Some(models) = market.get("models").and_then(Value::as_array) {
            for item in models {
                if let Some(id) = item.get("id").and_then(Value::as_str) {
                    market_ids.push(id.to_owned());
                    if let Some(kind) = item.get("kind").and_then(Value::as_str) {
                        market_kinds.insert(id.to_owned(), kind.to_owned());
                    }
                }
            }
        }
    }
    let mut catalog_prefixes: Vec<(String, String)> = Vec::new();
    if let Ok(catalog) = fetch_json(&format!("{NORM_ORIGIN}/api/v1/model-catalog"), None).await {
        if let Some(models) = catalog.get("models").and_then(Value::as_array) {
            for item in models {
                if let (Some(prefix), Some(kind)) = (
                    item.get("match").and_then(Value::as_str),
                    item.get("kind").and_then(Value::as_str),
                ) {
                    catalog_prefixes.push((prefix.to_ascii_lowercase(), kind.to_owned()));
                }
            }
        }
    }
    if let Some(token) = api_key.map(str::trim).filter(|v| !v.is_empty()) {
        if let Ok(token_models) =
            fetch_json(&format!("{NORM_BASE_URL}/models"), Some(token)).await
        {
            if let Some(data) = token_models.get("data").and_then(Value::as_array) {
                let mut ids: Vec<String> = data
                    .iter()
                    .filter_map(|item| item.get("id").and_then(Value::as_str))
                    .map(str::to_owned)
                    .collect();
                // Keep market popularity order first, then remaining token-specific models sorted.
                let market_rank: HashMap<&str, usize> = market_ids
                    .iter()
                    .enumerate()
                    .map(|(i, id)| (id.as_str(), i))
                    .collect();
                ids.sort_by(|a, b| {
                    match (market_rank.get(a.as_str()), market_rank.get(b.as_str())) {
                        (Some(ra), Some(rb)) => ra.cmp(rb),
                        (Some(_), None) => std::cmp::Ordering::Less,
                        (None, Some(_)) => std::cmp::Ordering::Greater,
                        (None, None) => a.cmp(b),
                    }
                });
                let (text_models, image_models) =
                    split_norm_models(&ids, &market_kinds, &catalog_prefixes);
                return Ok(NormModelList {
                    source: "token".to_owned(),
                    text_models,
                    image_models,
                });
            }
        }
    }
    if market_ids.is_empty() {
        return Err("Failed to load model list from Norm".to_owned());
    }
    let (text_models, image_models) =
        split_norm_models(&market_ids, &market_kinds, &catalog_prefixes);
    Ok(NormModelList {
        source: "market".to_owned(),
        text_models,
        image_models,
    })
}

pub fn normalize_image_prompt(prompt: &str) -> std::result::Result<String, String> {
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

pub fn normalize_image_size(size: Option<&str>) -> std::result::Result<&'static str, String> {
    match size.map(str::trim).filter(|v| !v.is_empty()) {
        None | Some("1536x1024") => Ok("1536x1024"),
        Some("1024x1024") => Ok("1024x1024"),
        Some("1024x1536") => Ok("1024x1536"),
        Some("auto") => Ok("auto"),
        Some(_) => Err("size must be one of 1536x1024, 1024x1024, 1024x1536, or auto".to_owned()),
    }
}

pub fn normalize_image_quality(quality: Option<&str>) -> std::result::Result<&'static str, String> {
    match quality.map(str::trim).filter(|v| !v.is_empty()) {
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
    let tail: String = trimmed
        .chars()
        .skip(count.saturating_sub(8_000))
        .collect();
    format!("{}\n\n[...]\n\n{}", head.trim_end(), tail.trim_start())
}

fn truncate_after_context(text: &str) -> String {
    let trimmed = text.trim();
    let count = trimmed.chars().count();
    if count <= MAX_PROMPT_CONTEXT_AFTER_CHARS {
        return trimmed.to_owned();
    }
    let head: String = trimmed.chars().take(5_000).collect();
    let tail: String = trimmed
        .chars()
        .skip(count.saturating_sub(1_000))
        .collect();
    format!("{}\n\n[...]\n\n{}", head.trim_end(), tail.trim_start())
}

pub fn build_image_prompt_context(
    title: &str,
    before: &str,
    after: &str,
) -> std::result::Result<String, String> {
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
) -> std::result::Result<SuggestedImagePrompt, String> {
    let value = structured_output(output, "prompt")?;
    let parsed: SuggestedImagePromptOutput = serde_json::from_value(value)
        .map_err(|_| format!("插图提示词响应缺少必需字段：{}", preview(output)))?;
    let raw_prompt = parsed.prompt.trim();
    if raw_prompt.is_empty() {
        return Err("AI 未返回有效的插图提示词".to_owned());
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

pub async fn suggest_image_prompt(
    config: &AiConfig,
    context: &str,
) -> std::result::Result<SuggestedImagePrompt, String> {
    let model = config.model_for("general");
    let response = call(
        config,
        &model,
        suggest_image_prompt_instructions(),
        context,
    )
    .await
    .map_err(|err| err.message)?;
    parse_suggested_image_prompt(&response.text, &model)
}

pub async fn generate_image(
    config: &AiConfig,
    prompt: &str,
    size: &str,
    quality: &str,
) -> std::result::Result<GeneratedImage, String> {
    let model = effective_image_model(&config.image_model);
    let endpoint = format!("{NORM_BASE_URL}/images/generations");
    let body = json!({
        "model": model,
        "prompt": prompt,
        "n": 1,
        "size": size,
        "quality": quality,
        "output_format": "png",
        "response_format": "b64_json",
    });
    let headers = Headers::new();
    headers
        .set("content-type", "application/json")
        .map_err(|e| e.to_string())?;
    headers
        .set("authorization", &format!("Bearer {}", config.api_key))
        .map_err(|e| e.to_string())?;
    let mut init = RequestInit::new();
    init.with_method(Method::Post)
        .with_headers(headers)
        .with_body(Some(JsValue::from_str(&body.to_string())));
    let request = Request::new_with_init(&endpoint, &init).map_err(|e| e.to_string())?;
    let mut response = Fetch::Request(request)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = response.status_code();
    let text = response.text().await.map_err(|e| e.to_string())?;
    if !(200..300).contains(&status) {
        let message = upstream_error_message(&text).unwrap_or_else(|| preview(&text));
        return Err(format!("AI 图像生成返回 {status}：{message}"));
    }
    let (bytes, revised_prompt) = parse_image_generation_response(&text)?;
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

fn parse_image_generation_response(
    body: &str,
) -> std::result::Result<(Vec<u8>, Option<String>), String> {
    let value: Value = serde_json::from_str(body)
        .map_err(|_| format!("AI 图像响应不是有效 JSON：{}", preview(body)))?;
    let item = value
        .get("data")
        .and_then(Value::as_array)
        .and_then(|items| items.first())
        .ok_or_else(|| {
            upstream_error_message(body)
                .unwrap_or_else(|| format!("AI 图像响应缺少 data：{}", preview(body)))
        })?;
    let b64_json = item
        .get("b64_json")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| "AI 图像响应缺少 b64_json 字段".to_owned())?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64_json)
        .map_err(|err| format!("AI 图像 base64 解码失败：{err}"))?;
    let revised_prompt = item
        .get("revised_prompt")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned);
    Ok((bytes, revised_prompt))
}

pub async fn run_document_task(
    config: &AiConfig,
    document: &DocumentDetail,
    task: AiTask,
) -> std::result::Result<AiRunOutput, String> {
    let input = format!(
        "Document kind: {}\nDocument title: {}\n\nDocument Markdown:\n{}",
        document.document.kind, document.document.title, document.revision.content
    );
    match task {
        AiTask::Metadata => {
            let instructions = metadata_instructions();
            let model = config.model_for("metadata");
            let response = call(config, &model, &instructions, &input)
                .await
                .map_err(|err| err.message)?;
            let (language, metadata) = parse_metadata_output(&response.text)?;
            let pretty = serde_json::to_string_pretty(&metadata)
                .map_err(|e| format!("序列化元数据失败：{e}"))?;
            let _ = language;
            Ok(AiRunOutput {
                output: pretty,
                proposed_content: None,
            })
        }
        AiTask::DetectLanguage => {
            let instructions = detect_language_instructions();
            let model = config.model_for("detect_language");
            let response = call(config, &model, &instructions, &input)
                .await
                .map_err(|err| err.message)?;
            let detected =
                normalize_language(response.text.trim()).unwrap_or_else(|| "und".to_owned());
            Ok(AiRunOutput {
                output: detected,
                proposed_content: None,
            })
        }
        AiTask::Polish => {
            let instructions = polish_instructions();
            let model = config.model_for("polish");
            let response = call(config, &model, &instructions, &input)
                .await
                .map_err(|err| err.message)?;
            let polished = response.text.trim().to_owned();
            if polished.is_empty() {
                return Err("AI 润色响应为空".to_owned());
            }
            Ok(AiRunOutput {
                output: polished.clone(),
                proposed_content: Some(polished),
            })
        }
    }
}

pub async fn process(db: &Db, request_id: &str) -> std::result::Result<AiOutcome, AiProcessError> {
    let Some(request) = db
        .ai_request(request_id)
        .await
        .map_err(|e| AiProcessError::without_id(e.to_string()))?
    else {
        return Err(AiProcessError::without_id("AI 请求已不存在"));
    };
    let Some(document) = db
        .published_revision(&request.document_id, &request.source_revision_id)
        .await
        .map_err(|e| AiProcessError::without_id(e.to_string()))?
    else {
        return Ok(AiOutcome {
            summary: "已被更新的发布版本取代".to_owned(),
            request_id: None,
            metadata: None,
            translation: None,
        });
    };
    let Some(config) = db
        .user_ai_config(&document.owner_id)
        .await
        .map_err(|e| AiProcessError::without_id(e.to_string()))?
    else {
        return Err(AiProcessError::without_id(
            "文档作者尚未在设置中配置 Norm API Token",
        ));
    };

    match request.task.as_str() {
        "metadata" => {
            let instructions = metadata_instructions();
            let input = format!(
                "Document title:\n{}\n\nDocument Markdown:\n{}",
                document.title, document.content
            );
            let model = config.model_for(request.task.as_str());
            let response = call(&config, &model, &instructions, &input).await?;
            let (language, metadata) = parse_metadata_output(&response.text)
                .map_err(|msg| AiProcessError::with_id(msg, response.request_id.clone()))?;
            Ok(AiOutcome {
                summary: format!("已提取元数据（{}）", language),
                request_id: response.request_id,
                metadata: Some((language, metadata)),
                translation: None,
            })
        }
        "translate" => {
            let target = request.target_language.clone();
            if target.trim().is_empty() {
                return Err(AiProcessError::without_id("翻译任务缺少目标语言"));
            }
            let source = if document.source_language.trim().is_empty() {
                "und".to_owned()
            } else {
                document.source_language.clone()
            };
            let source_metadata_json = db
                .source_metadata_json(&request.document_id, &request.source_revision_id, &source)
                .await
                .map_err(|e| AiProcessError::without_id(e.to_string()))?
                .unwrap_or_else(|| "{}".to_owned());
            let instructions = translation_instructions(&source, &target);
            let input = format!(
                "Source language: {source}\nTarget language: {target}\n\nDocument title:\n{}\n\nDocument Markdown:\n{}\n\nSource editorial metadata JSON:\n{}",
                document.title, document.content, source_metadata_json
            );
            let model = config.model_for(request.task.as_str());
            let response = call(&config, &model, &instructions, &input).await?;
            let value = structured_output(&response.text, "title")
                .map_err(|msg| AiProcessError::with_id(msg, response.request_id.clone()))?;
            let mut parsed: TranslationOutput = serde_json::from_value(value).map_err(|_| {
                AiProcessError::with_id(
                    format!("翻译响应缺少必需字段：{}", preview(&response.text)),
                    response.request_id.clone(),
                )
            })?;
            if parsed.title.trim().is_empty() || parsed.content.trim().is_empty() {
                return Err(AiProcessError::with_id(
                    format!("翻译响应不完整：{}", preview(&response.text)),
                    response.request_id.clone(),
                ));
            }
            if parsed.metadata.inferred_lang.trim().is_empty() {
                parsed.metadata.inferred_lang = target.clone();
            }
            Ok(AiOutcome {
                summary: format!("已翻译为 {}", target),
                request_id: response.request_id,
                metadata: None,
                translation: Some((target, parsed.title, parsed.content, parsed.metadata)),
            })
        }
        other => Err(AiProcessError::without_id(format!(
            "该版本暂不支持任务 {other}"
        ))),
    }
}

fn parse_metadata_output(output: &str) -> std::result::Result<(String, PublishedMetadata), String> {
    let parsed: MetadataOutput =
        serde_json::from_value(structured_output(output, "inferred_lang")?)
            .map_err(|_| format!("元数据响应缺少必需字段：{}", preview(output)))?;
    let language = normalize_language(&parsed.inferred_lang)
        .ok_or_else(|| format!("元数据响应里的 inferred_lang 不可用：{}", preview(output)))?;
    let metadata = PublishedMetadata {
        description: parsed.description,
        summary: parsed.summary,
        short_summary: parsed.short_summary,
        tags: parsed.tags,
        inferred_date: parsed.inferred_date,
        inferred_lang: language.clone(),
        key_points: parsed.key_points,
        audience: parsed.audience,
    };
    if metadata.is_empty() {
        return Err(format!("元数据响应为空：{}", preview(output)));
    }
    Ok((language, metadata))
}

async fn call(
    config: &AiConfig,
    model: &str,
    instructions: &str,
    input: &str,
) -> std::result::Result<CallOutput, AiProcessError> {
    let endpoint = format!("{NORM_BASE_URL}/responses");
    let body = json!({
        "model": effective_text_model(model),
        "instructions": instructions,
        "stream": true,
        "input": [{ "role": "user", "content": [{ "type": "input_text", "text": input }] }]
    });
    let headers = Headers::new();
    headers
        .set("content-type", "application/json")
        .map_err(|e| AiProcessError::without_id(e.to_string()))?;
    headers
        .set("authorization", &format!("Bearer {}", config.api_key))
        .map_err(|e| AiProcessError::without_id(e.to_string()))?;
    let mut init = RequestInit::new();
    init.with_method(Method::Post)
        .with_headers(headers)
        .with_body(Some(JsValue::from_str(&body.to_string())));
    let request = Request::new_with_init(&endpoint, &init)
        .map_err(|e| AiProcessError::without_id(e.to_string()))?;
    let mut response = Fetch::Request(request)
        .send()
        .await
        .map_err(|e| AiProcessError::without_id(e.to_string()))?;
    let request_id = extract_request_id(response.headers());
    let status = response.status_code();
    let text = response
        .text()
        .await
        .map_err(|e| AiProcessError::with_id(e.to_string(), request_id.clone()))?;
    if !(200..300).contains(&status) {
        return Err(AiProcessError::with_id(
            format!("AI 服务返回 {status}：{}", preview(&text)),
            request_id,
        ));
    }
    let output = output_text(&text).ok_or_else(|| {
        let message = response_error_message(&text)
            .unwrap_or_else(|| format!("AI 响应里没有文本输出：{}", preview(&text)));
        AiProcessError::with_id(message, request_id.clone())
    })?;
    Ok(CallOutput {
        text: output,
        request_id,
    })
}

fn extract_request_id(headers: &Headers) -> Option<String> {
    headers
        .get("x-norm-request-id")
        .ok()
        .flatten()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn output_text(body: &str) -> Option<String> {
    let events: Vec<Value> = body
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .filter_map(|data| serde_json::from_str::<Value>(data.trim()).ok())
        .collect();
    let collect = |kind: &str, pick: fn(&Value) -> Option<String>| -> String {
        events
            .iter()
            .filter(|event| event.get("type").and_then(Value::as_str) == Some(kind))
            .filter_map(pick)
            .collect()
    };
    let done = collect("response.output_text.done", |event| {
        event.get("text").and_then(Value::as_str).map(str::to_owned)
    });
    if !done.trim().is_empty() {
        return Some(done);
    }
    let delta = collect("response.output_text.delta", |event| {
        event
            .get("delta")
            .and_then(Value::as_str)
            .map(str::to_owned)
    });
    if !delta.trim().is_empty() {
        return Some(delta);
    }
    events
        .iter()
        .find(|event| event.get("type").and_then(Value::as_str) == Some("response.completed"))
        .and_then(|event| event.get("response"))
        .and_then(|response| response.get("output"))
        .and_then(Value::as_array)
        .map(|output| output.iter().filter_map(item_text).collect::<String>())
        .filter(|text| !text.trim().is_empty())
}

fn response_error_message(body: &str) -> Option<String> {
    for line in body.lines() {
        let Some(data) = line.strip_prefix("data:") else {
            continue;
        };
        let Ok(event) = serde_json::from_str::<Value>(data.trim()) else {
            continue;
        };
        if let Some(message) = event
            .get("error")
            .and_then(|err| err.get("message").or(Some(err)))
            .and_then(Value::as_str)
        {
            if !message.trim().is_empty() {
                return Some(format!("AI 上游错误：{}", preview(message)));
            }
        }
        if let Some(message) = event
            .get("response")
            .and_then(|resp| resp.get("error"))
            .and_then(|err| err.get("message").or(Some(err)))
            .and_then(Value::as_str)
        {
            if !message.trim().is_empty() {
                return Some(format!("AI 上游错误：{}", preview(message)));
            }
        }
    }
    serde_json::from_str::<Value>(body).ok().and_then(|value| {
        value
            .get("error")
            .and_then(|err| err.get("message").or(Some(err)))
            .and_then(Value::as_str)
            .filter(|msg| !msg.trim().is_empty())
            .map(|msg| format!("AI 上游错误：{}", preview(msg)))
    })
}

fn item_text(item: &Value) -> Option<String> {
    item.get("content")
        .and_then(Value::as_array)
        .map(|parts| {
            parts
                .iter()
                .filter_map(|part| part.get("text").and_then(Value::as_str))
                .collect::<String>()
        })
        .filter(|text| !text.trim().is_empty())
}

fn structured_output(output: &str, required: &str) -> std::result::Result<Value, String> {
    let trimmed = output.trim();
    let stripped = strip_code_fence(trimmed);
    let value: Value = serde_json::from_str(stripped)
        .or_else(|_| {
            extract_json_object(stripped)
                .ok_or(())
                .and_then(|slice| serde_json::from_str::<Value>(slice).map_err(|_| ()))
        })
        .map_err(|_| format!("AI 输出不是 JSON：{}", preview(output)))?;
    if value.get(required).is_none() {
        return Err(format!("AI 输出缺少字段 {required}：{}", preview(output)));
    }
    Ok(value)
}

fn strip_code_fence(value: &str) -> &str {
    let trimmed = value.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        let after_lang = rest.split_once('\n').map(|(_, body)| body).unwrap_or(rest);
        if let Some(inner) = after_lang.strip_suffix("```") {
            return inner.trim();
        }
    }
    trimmed
}

fn extract_json_object(value: &str) -> Option<&str> {
    let start = value.find('{')?;
    let end = value.rfind('}')?;
    (end > start).then(|| &value[start..=end])
}

pub fn normalize_language(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() || value.eq_ignore_ascii_case("und") {
        return None;
    }
    let mut parts = value.split(['-', '_']);
    let language = parts.next()?.to_ascii_lowercase();
    if language.len() < 2 {
        return None;
    }
    let mut normalized = language;
    for part in parts {
        if part.is_empty() {
            continue;
        }
        if part.len() == 2 {
            normalized.push('-');
            normalized.push_str(&part.to_ascii_uppercase());
        } else {
            normalized.push('-');
            normalized.push_str(part);
        }
    }
    Some(normalized)
}

fn metadata_instructions() -> String {
    "You are Docs' editorial metadata assistant. Extract structured metadata from Markdown without inventing facts, sources, or dates. Return JSON only with these fields: description (one sentence, at most 100 characters when practical), summary (one paragraph), short_summary (2-3 sentences for an article list or RSS description), tags (3-8 concise strings), inferred_date (YYYY-MM-DD or an empty string), inferred_lang (the document's original language as a canonical BCP 47 tag such as zh-CN, en-US, ja-JP, or es-ES), key_points (3-5 concise strings), audience (a short description).".to_owned()
}

fn detect_language_instructions() -> String {
    "You are Docs' language detector. Read the document title and Markdown, then return only its original language as a canonical BCP 47 tag such as zh-CN, en-US, ja-JP, or es-ES. Do not add explanation, punctuation, or Markdown. If the language cannot be determined, return und.".to_owned()
}

fn polish_instructions() -> String {
    "You are Docs' Markdown editing assistant. Polish the complete document for clarity, flow, precision, and concise professional tone while preserving the author's facts, intent, and voice. Return only the revised GitHub Flavored Markdown. Preserve every Markdown structure and meaning: headings, links and URLs, inline code, code blocks, Mermaid syntax, images, task lists, tables, HTML, frontmatter, and formulas. Do not add sources, claims, or editorial commentary.".to_owned()
}

fn translation_instructions(source_language: &str, target_language: &str) -> String {
    format!(
        "You are Docs' Markdown translation assistant. Translate the title, complete GitHub Flavored Markdown document, and editorial metadata from {source_language} into {target_language}. Preserve every Markdown structure and all factual meaning: headings, links and their URLs, code blocks, inline code, formulas, images, task lists, tables, HTML, and frontmatter. For Mermaid fenced code blocks, preserve valid Mermaid syntax, identifiers, directives, relationships, and edge operators; translate only reader-facing labels, titles, and subgraph labels. Do not change non-text elements or code. Translate description, summary, short_summary, tags, key_points and audience. Preserve inferred_date and set metadata.inferred_lang to {target_language}. Use fluent, idiomatic language for a reader familiar with the subject. Return only a JSON object with string fields title and content and an object field metadata."
    )
}

fn preview(output: &str) -> String {
    let mut preview: String = output.chars().take(300).collect();
    if output.chars().count() > 300 {
        preview.push('…');
    }
    preview
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_norm_sse_events() {
        let sse_done = "event: response.output_text.done\ndata: {\"type\":\"response.output_text.done\",\"text\":\"hello done\"}\n";
        assert_eq!(output_text(sse_done).as_deref(), Some("hello done"));

        let sse_delta = "data: {\"type\":\"response.output_text.delta\",\"delta\":\"hel\"}\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"lo\"}\n";
        assert_eq!(output_text(sse_delta).as_deref(), Some("hello"));

        let sse_completed = "data: {\"type\":\"response.completed\",\"response\":{\"output\":[{\"type\":\"message\",\"content\":[{\"type\":\"output_text\",\"text\":\"done\"}]}]}}\n";
        assert_eq!(output_text(sse_completed).as_deref(), Some("done"));

        let failed = "data: {\"type\":\"response.failed\",\"response\":{\"error\":{\"message\":\"upstream overloaded\"}}}\n";
        assert_eq!(output_text(failed), None);
        assert!(response_error_message(failed)
            .unwrap_or_default()
            .contains("upstream overloaded"));
    }

    #[test]
    fn extracts_structured_metadata_from_fenced_and_prose_outputs() {
        let fenced = "```json\n{\"inferred_lang\":\"zh_cn\",\"description\":\"简短描述\",\"summary\":\"一段总结\",\"tags\":[\"Docs\"]}\n```";
        let (lang, meta) = parse_metadata_output(fenced).expect("fenced metadata");
        assert_eq!(lang, "zh-CN");
        assert_eq!(meta.description, "简短描述");
        assert_eq!(meta.tags, vec!["Docs"]);

        let wrapped = "Here is the JSON:\n```\n{\"inferred_lang\":\"en-us\",\"description\":\"Short desc\",\"summary\":\"Summary\"}\n```\nThanks!";
        let (lang2, meta2) = parse_metadata_output(wrapped).expect("wrapped metadata");
        assert_eq!(lang2, "en-US");
        assert_eq!(meta2.description, "Short desc");
    }

    #[test]
    fn parses_all_interactive_ai_tasks() {
        assert_eq!(AiTask::parse("metadata"), Some(AiTask::Metadata));
        assert_eq!(
            AiTask::parse("detect_language"),
            Some(AiTask::DetectLanguage)
        );
        assert_eq!(AiTask::parse("polish"), Some(AiTask::Polish));
        assert_eq!(AiTask::parse("unknown"), None);
    }

    #[test]
    fn validates_and_parses_image_generation_payloads() {
        assert_eq!(effective_image_model(""), DEFAULT_IMAGE_MODEL);
        assert_eq!(effective_image_model("  gpt-image-2  "), "gpt-image-2");
        assert_eq!(normalize_image_size(None).unwrap(), "1536x1024");
        assert_eq!(
            normalize_image_size(Some("1024x1024")).unwrap(),
            "1024x1024"
        );
        assert!(normalize_image_size(Some("999x999")).is_err());
        assert_eq!(normalize_image_quality(None).unwrap(), "medium");
        assert_eq!(normalize_image_quality(Some("high")).unwrap(), "high");
        assert!(normalize_image_quality(Some("ultra")).is_err());
        assert!(normalize_image_prompt("   ").is_err());

        let png = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        let encoded = base64::engine::general_purpose::STANDARD.encode(png);
        assert_eq!(effective_text_model(""), DEFAULT_TEXT_MODEL);
        assert_eq!(effective_text_model("  gpt-5.4  "), "gpt-5.4");
        let payload = json!({
            "data": [{
                "b64_json": encoded,
                "revised_prompt": "A minimalist architectural line drawing"
            }]
        })
        .to_string();
        let (bytes, revised) = parse_image_generation_response(&payload).unwrap();
        assert_eq!(bytes, png);
        assert_eq!(
            revised.as_deref(),
            Some("A minimalist architectural line drawing")
        );

        let err_json = r#"{"error":{"message":"image model unavailable"}}"#;
        assert_eq!(
            upstream_error_message(err_json).as_deref(),
            Some("image model unavailable")
        );
    }

    #[test]
    fn resolves_per_scenario_models_and_splits_norm_catalog() {
        let cfg = AiConfig {
            model: "deepseek-v4.1-flash".to_owned(),
            image_model: "gpt-image-2".to_owned(),
            task_models: AiTaskModels {
                metadata: Some("kimi-k3.1-pro".to_owned()),
                translate: Some("  ".to_owned()),
                polish: Some("claude-sonnet-5.5".to_owned()),
                detect_language: None,
            },
            api_key: "sk-norm-test".to_owned(),
        };
        assert_eq!(cfg.model_for("general"), "deepseek-v4.1-flash");
        assert_eq!(cfg.model_for("metadata"), "kimi-k3.1-pro");
        assert_eq!(cfg.model_for("translate"), "deepseek-v4.1-flash");
        assert_eq!(cfg.model_for("polish"), "claude-sonnet-5.5");
        assert_eq!(cfg.model_for("detect_language"), "deepseek-v4.1-flash");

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
            "deepseek-v4.1-flash".to_owned(),
        ];
        let (text, image) = split_norm_models(&ids, &market, &catalog);
        assert_eq!(text, vec!["deepseek-v4.1-flash", "claude-sonnet-5.5"]);
        assert_eq!(image, vec!["gpt-image-2.6-flare", "gpt-image-1.5"]);
    }
}
