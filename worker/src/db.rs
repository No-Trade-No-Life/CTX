//! D1 data layer. 只读公开面（第一阶段），字段名与 axum 版 SQL 对齐。
use serde::Deserialize;
use serde_json::Value;
use worker::wasm_bindgen::JsValue;
use worker::*;

use crate::models::{
    AiConfiguration, AiTaskModels, AiRequest, AiRun, ApiKey, Document, DocumentComment, DocumentDetail,
    DocumentMove, DocumentReader, DocumentRevision, DocumentSave, DocumentViewStats,
    MoveDocumentOutcome, NewDocument, NewDocumentComment, PublicDocumentDetail,
    PublicDocumentSummary, PublicUserProfile, PublishedMetadata,
};

pub fn now() -> i64 {
    (js_sys::Date::now() / 1000.0) as i64
}

pub fn jstr(v: &str) -> JsValue {
    JsValue::from_str(v)
}

const STALE_RUNNING_SECONDS: i64 = 120;

pub struct Db {
    d1: D1Database,
}

#[derive(Deserialize)]
struct PublicationRow {
    id: String,
    owner_id: String,
    title: String,
    content: String,
    source_language: String,
    visibility: String,
    source_revision_id: String,
    published_at: i64,
}

#[derive(Deserialize)]
struct CommentRow {
    id: String,
    document_id: String,
    author_id: String,
    language: String,
    content: String,
    quote: Option<String>,
    prefix: Option<String>,
    suffix: Option<String>,
    created_at: i64,
}

#[derive(Deserialize)]
struct StatsRow {
    views_total: i64,
    views_human: i64,
    views_unique_human: i64,
}

impl Db {
    pub fn new(env: &Env) -> Result<Self> {
        Ok(Self { d1: env.d1("DB")? })
    }

    async fn all<T: for<'a> Deserialize<'a>>(&self, sql: &str, params: Vec<JsValue>) -> Result<Vec<T>> {
        let stmt = self.d1.prepare(sql);
        let stmt = if params.is_empty() { stmt } else { stmt.bind(&params)? };
        stmt.all().await?.results::<T>()
    }

    async fn first<T: for<'a> Deserialize<'a>>(&self, sql: &str, params: Vec<JsValue>) -> Result<Option<T>> {
        let stmt = self.d1.prepare(sql);
        let stmt = if params.is_empty() { stmt } else { stmt.bind(&params)? };
        stmt.first::<T>(None).await
    }

    pub async fn run(&self, sql: &str, params: Vec<JsValue>) -> Result<usize> {
        let stmt = self.d1.prepare(sql);
        let stmt = if params.is_empty() { stmt } else { stmt.bind(&params)? };
        let result = stmt.run().await?;
        if let Some(error) = result.error() {
            return Err(Error::RustError(error));
        }
        Ok(result.meta()?.and_then(|m| m.changes).unwrap_or(0))
    }

    async fn view_stats(&self, document_id: &str) -> Result<DocumentViewStats> {
        let row: Option<StatsRow> = self
            .first(
                "SELECT views_total, views_human, views_unique_human FROM document_view_stats WHERE document_id = ?1",
                vec![jstr(document_id)],
            )
            .await?;
        Ok(match row {
            Some(r) => DocumentViewStats {
                total: u64::try_from(r.views_total).unwrap_or(0),
                human: u64::try_from(r.views_human).unwrap_or(0),
                unique_human: u64::try_from(r.views_unique_human).unwrap_or(0),
            },
            None => DocumentViewStats::default(),
        })
    }

    async fn translation(&self, id: &str, revision: &str, language: &str) -> Result<Option<(String, String)>> {
        #[derive(Deserialize)]
        struct T { title: String, content: String }
        let row: Option<T> = self
            .first(
                "SELECT title, content FROM document_translations WHERE document_id = ?1 AND source_revision_id = ?2 AND language = ?3",
                vec![jstr(id), jstr(revision), jstr(language)],
            )
            .await?;
        Ok(row.map(|t| (t.title, t.content)))
    }

    async fn metadata_exists(&self, id: &str, revision: &str, language: &str) -> Result<bool> {
        #[derive(Deserialize)]
        struct One { #[allow(dead_code)] one: i64 }
        let row: Option<One> = self
            .first(
                "SELECT 1 AS one FROM document_metadata WHERE document_id = ?1 AND source_revision_id = ?2 AND language = ?3",
                vec![jstr(id), jstr(revision), jstr(language)],
            )
            .await?;
        Ok(row.is_some())
    }

    async fn metadata_json(&self, id: &str, revision: &str, language: &str) -> Result<Option<String>> {
        #[derive(Deserialize)]
        struct M { metadata_json: String }
        let row: Option<M> = self
            .first(
                "SELECT metadata_json FROM document_metadata WHERE document_id = ?1 AND source_revision_id = ?2 AND language = ?3",
                vec![jstr(id), jstr(revision), jstr(language)],
            )
            .await?;
        Ok(row.map(|m| m.metadata_json))
    }

    async fn published_metadata(&self, p: &PublicationRow, language: &str) -> Result<(PublishedMetadata, bool)> {
        if let Some(json) = self.metadata_json(&p.id, &p.source_revision_id, language).await? {
            return Ok((metadata_from_json(&json), false));
        }
        if language == p.source_language {
            return Ok((PublishedMetadata::default(), false));
        }
        let source = self.metadata_json(&p.id, &p.source_revision_id, &p.source_language).await?;
        Ok((source.as_deref().map(metadata_from_json).unwrap_or_default(), true))
    }

    async fn ai_request_status(&self, id: &str, revision: &str, task: &str, language: &str) -> Result<Option<String>> {
        #[derive(Deserialize)]
        struct S {
            status: String,
            started_at: Option<i64>,
        }
        let row: Option<S> = self
            .first(
                "SELECT status, started_at FROM ai_requests WHERE document_id = ?1 AND source_revision_id = ?2 AND task = ?3 AND target_language = ?4 ORDER BY created_at DESC LIMIT 1",
                vec![jstr(id), jstr(revision), jstr(task), jstr(language)],
            )
            .await?;
        let stale_before = now().saturating_sub(STALE_RUNNING_SECONDS);
        Ok(row.and_then(|s| match s.status.as_str() {
            "running" if s.started_at.unwrap_or(0) >= stale_before => Some("running".to_owned()),
            "failed" => Some("failed".to_owned()),
            _ => None,
        }))
    }

    async fn profile_summary_status(&self, id: &str, revision: &str) -> Result<Option<String>> {
        #[derive(Deserialize)]
        struct S {
            status: String,
            started_at: Option<i64>,
        }
        let row: Option<S> = self
            .first(
                "SELECT status, started_at FROM ai_requests WHERE document_id = ?1 AND source_revision_id = ?2 AND target_language = '' AND task LIKE 'profile_%' ORDER BY CASE status WHEN 'running' THEN 1 WHEN 'failed' THEN 2 ELSE 3 END, created_at DESC LIMIT 1",
                vec![jstr(id), jstr(revision)],
            )
            .await?;
        let stale_before = now().saturating_sub(STALE_RUNNING_SECONDS);
        Ok(row.and_then(|s| match s.status.as_str() {
            "running" if s.started_at.unwrap_or(0) >= stale_before => Some("running".to_owned()),
            "failed" => Some("failed".to_owned()),
            _ => None,
        }))
    }

    async fn translation_languages(&self, id: &str, revision: &str) -> Result<Vec<String>> {
        #[derive(Deserialize)]
        struct L { language: String }
        let rows: Vec<L> = self
            .all(
                "SELECT language FROM document_translations WHERE document_id = ?1 AND source_revision_id = ?2 ORDER BY language",
                vec![jstr(id), jstr(revision)],
            )
            .await?;
        Ok(rows.into_iter().map(|l| l.language).collect())
    }

    pub async fn public_documents(&self, language: Option<&str>) -> Result<Vec<PublicDocumentSummary>> {
        let publications: Vec<PublicationRow> = self
            .all(
                "SELECT d.id, d.owner_id, d.published_title AS title, r.content, d.published_source_language AS source_language, d.visibility, d.published_revision_id AS source_revision_id, d.published_at FROM documents d JOIN document_revisions r ON r.id = d.published_revision_id AND r.document_id = d.id WHERE d.document_kind = 'article' AND d.status = 'published' AND d.visibility = 'public' AND d.published_title IS NOT NULL AND d.published_at IS NOT NULL AND d.published_source_language IS NOT NULL ORDER BY d.published_at DESC, d.id DESC",
                vec![],
            )
            .await?;
        if publications.is_empty() {
            return Ok(Vec::new());
        }

        // 一次性批量取回所有已发布版本的翻译标题、元数据与 AI 状态，避免逐篇 N+1 往返。
        let revisions: Vec<String> = publications.iter().map(|p| p.source_revision_id.clone()).collect();
        let mut translated_titles: std::collections::HashMap<(String, String), String> = std::collections::HashMap::new();
        let mut metadata_rows: std::collections::HashMap<(String, String), String> = std::collections::HashMap::new();
        let mut request_status: std::collections::HashMap<(String, String, String), String> = std::collections::HashMap::new();

        for chunk in revisions.chunks(50) {
            let placeholders = (1..=chunk.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(",");
            let params = || chunk.iter().map(|r| jstr(r)).collect::<Vec<JsValue>>();

            #[derive(Deserialize)]
            struct T { document_id: String, language: String, title: String }
            let rows: Vec<T> = self
                .all(
                    &format!("SELECT document_id, language, title FROM document_translations WHERE source_revision_id IN ({placeholders})"),
                    params(),
                )
                .await?;
            for row in rows {
                translated_titles.insert((row.document_id, row.language), row.title);
            }

            #[derive(Deserialize)]
            struct M { document_id: String, language: String, metadata_json: String }
            let rows: Vec<M> = self
                .all(
                    &format!("SELECT document_id, language, metadata_json FROM document_metadata WHERE source_revision_id IN ({placeholders})"),
                    params(),
                )
                .await?;
            for row in rows {
                metadata_rows.insert((row.document_id, row.language), row.metadata_json);
            }

            #[derive(Deserialize)]
            struct S {
                document_id: String,
                task: String,
                target_language: String,
                status: String,
                started_at: Option<i64>,
            }
            let stale_before = now().saturating_sub(STALE_RUNNING_SECONDS);
            let rows: Vec<S> = self
                .all(
                    &format!("SELECT document_id, task, target_language, status, started_at FROM ai_requests WHERE source_revision_id IN ({placeholders}) ORDER BY created_at"),
                    params(),
                )
                .await?;
            for row in rows {
                let effective = match row.status.as_str() {
                    "running" if row.started_at.unwrap_or(0) >= stale_before => Some("running"),
                    "failed" => Some("failed"),
                    _ => None,
                };
                if let Some(status) = effective {
                    request_status.insert((row.document_id, row.task, row.target_language), status.to_owned());
                }
            }
        }

        let mut summaries = Vec::with_capacity(publications.len());
        for p in &publications {
            let target = language.filter(|l| *l != p.source_language);
            let translated_title = target.and_then(|l| translated_titles.get(&(p.id.clone(), l.to_owned())).cloned());
            let has_metadata = target.is_some_and(|l| metadata_rows.contains_key(&(p.id.clone(), l.to_owned())));
            let (title, language) = match (translated_title, has_metadata) {
                (Some(title), true) => (title, target.unwrap_or_default().to_owned()),
                _ => (p.title.clone(), p.source_language.clone()),
            };
            let (metadata, is_metadata_fallback) = match metadata_rows.get(&(p.id.clone(), language.clone())) {
                Some(json) => (metadata_from_json(json), false),
                None if language == p.source_language => (PublishedMetadata::default(), false),
                None => {
                    let source = metadata_rows.get(&(p.id.clone(), p.source_language.clone()));
                    (source.map(|json| metadata_from_json(json)).unwrap_or_default(), true)
                }
            };
            let metadata_status = if metadata.is_empty() {
                request_status.get(&(p.id.clone(), "metadata".to_owned(), String::new())).cloned()
            } else {
                None
            };
            summaries.push(PublicDocumentSummary {
                id: p.id.clone(),
                owner_id: p.owner_id.clone(),
                title,
                metadata,
                language,
                is_metadata_fallback,
                metadata_status,
                published_at: p.published_at,
            });
        }
        Ok(summaries)
    }

    #[allow(dead_code)]
    async fn summary(&self, p: &PublicationRow, requested: Option<&str>) -> Result<PublicDocumentSummary> {
        let target = requested.filter(|l| *l != p.source_language);
        let translated = match target {
            Some(l) => self.translation(&p.id, &p.source_revision_id, l).await?,
            None => None,
        };
        let has_metadata = match target {
            Some(l) => self.metadata_exists(&p.id, &p.source_revision_id, l).await?,
            None => false,
        };
        let (title, language) = match (translated, has_metadata) {
            (Some((title, _)), true) => (title, target.unwrap_or_default().to_owned()),
            _ => (p.title.clone(), p.source_language.clone()),
        };
        let (metadata, is_metadata_fallback) = self.published_metadata(p, &language).await?;
        let metadata_status = if metadata.is_empty() {
            self.ai_request_status(&p.id, &p.source_revision_id, "metadata", "").await?
        } else {
            None
        };
        Ok(PublicDocumentSummary {
            id: p.id.clone(),
            owner_id: p.owner_id.clone(),
            title,
            metadata,
            language,
            is_metadata_fallback,
            metadata_status,
            published_at: p.published_at,
        })
    }

    async fn detail(&self, p: &PublicationRow, requested: Option<&str>) -> Result<PublicDocumentDetail> {
        let target = requested.filter(|l| *l != p.source_language);
        let translated = match target {
            Some(l) => self.translation(&p.id, &p.source_revision_id, l).await?,
            None => None,
        };
        let has_metadata = match target {
            Some(l) => self.metadata_exists(&p.id, &p.source_revision_id, l).await?,
            None => false,
        };
        let (title, content, language, content_fallback) = match (translated, has_metadata) {
            (Some((title, content)), true) => (title, content, target.unwrap_or_default().to_owned(), false),
            _ => (p.title.clone(), p.content.clone(), p.source_language.clone(), target.is_some()),
        };
        let (metadata, is_metadata_fallback) = self.published_metadata(p, &language).await?;
        let metadata_status = if metadata.is_empty() {
            match self.ai_request_status(&p.id, &p.source_revision_id, "metadata", "").await? {
                Some(status) => Some(status),
                None => self.profile_summary_status(&p.id, &p.source_revision_id).await?,
            }
        } else {
            None
        };
        let translation_fallback = content_fallback || is_metadata_fallback;
        let translation_status = if translation_fallback {
            match target {
                Some(l) => self.ai_request_status(&p.id, &p.source_revision_id, "translate", l).await?,
                None => None,
            }
        } else {
            None
        };
        let translations = self.translation_languages(&p.id, &p.source_revision_id).await?;
        let available_languages = crate::seo::dedup_languages(&p.source_language, &translations);
        Ok(PublicDocumentDetail {
            id: p.id.clone(),
            owner_id: p.owner_id.clone(),
            title,
            content,
            source_language: p.source_language.clone(),
            language,
            visibility: p.visibility.clone(),
            available_languages,
            metadata,
            is_metadata_fallback,
            metadata_status,
            requested_language: requested.map(str::to_owned),
            translation_status,
            is_translation_fallback: translation_fallback,
            published_at: p.published_at,
            views: self.view_stats(&p.id).await?,
        })
    }

    pub async fn read_document(
        &self,
        id: &str,
        requested: Option<&str>,
        viewer: Option<&str>,
    ) -> Result<Option<Result<PublicDocumentDetail, ()>>> {
        #[derive(Deserialize)]
        struct Row {
            id: String,
            owner_id: String,
            title: String,
            content: String,
            source_language: String,
            visibility: String,
            source_revision_id: String,
            published_at: i64,
            can_read: i64,
        }
        let row: Option<Row> = self
            .first(
                "SELECT d.id, d.owner_id, d.published_title AS title, r.content, d.published_source_language AS source_language, d.visibility, d.published_revision_id AS source_revision_id, d.published_at, CASE WHEN d.visibility = 'public' OR d.owner_id = ?2 OR EXISTS (SELECT 1 FROM document_readers rd WHERE rd.document_id = d.id AND rd.user_id = ?2) THEN 1 ELSE 0 END AS can_read FROM documents d JOIN document_revisions r ON r.id = d.published_revision_id AND r.document_id = d.id WHERE d.id = ?1 AND d.document_kind = 'article' AND d.status = 'published' AND d.published_title IS NOT NULL AND d.published_at IS NOT NULL AND d.published_source_language IS NOT NULL",
                vec![jstr(id), jstr(viewer.unwrap_or(""))],
            )
            .await?;
        let Some(row) = row else { return Ok(None) };
        if row.can_read == 0 {
            return Ok(Some(Err(())));
        }
        let publication = PublicationRow {
            id: row.id,
            owner_id: row.owner_id,
            title: row.title,
            content: row.content,
            source_language: row.source_language,
            visibility: row.visibility,
            source_revision_id: row.source_revision_id,
            published_at: row.published_at,
        };
        Ok(Some(Ok(self.detail(&publication, requested).await?)))
    }

    pub async fn public_comments(&self, document_id: &str, language: &str) -> Result<Vec<DocumentComment>> {
        let rows: Vec<CommentRow> = self
            .all(
                "SELECT c.id, c.document_id, c.author_id, c.language, c.content, c.quote, c.prefix, c.suffix, c.created_at FROM document_comments c JOIN documents d ON d.id = c.document_id WHERE c.document_id = ?1 AND c.language = ?2 AND c.source_revision_id = d.published_revision_id AND d.document_kind = 'article' AND d.status = 'published' AND d.visibility = 'public' ORDER BY c.created_at, c.rowid",
                vec![jstr(document_id), jstr(language)],
            )
            .await?;
        Ok(rows
            .into_iter()
            .map(|r| DocumentComment {
                id: r.id,
                document_id: r.document_id,
                author_id: r.author_id,
                language: r.language,
                content: r.content,
                quote: r.quote,
                prefix: r.prefix,
                suffix: r.suffix,
                created_at: r.created_at,
            })
            .collect())
    }

    pub async fn public_user_profile(&self, owner_id: &str, requested: Option<&str>) -> Result<PublicUserProfile> {
        let profile_row: Option<PublicationRow> = self
            .first(
                "SELECT d.id, d.owner_id, d.published_title AS title, r.content, d.published_source_language AS source_language, d.visibility, d.published_revision_id AS source_revision_id, d.published_at FROM documents d JOIN document_revisions r ON r.id = d.published_revision_id AND r.document_id = d.id WHERE d.owner_id = ?1 AND d.document_kind = 'profile' AND d.status = 'published' AND d.visibility = 'public' AND d.published_title IS NOT NULL AND d.published_at IS NOT NULL AND d.published_source_language IS NOT NULL",
                vec![jstr(owner_id)],
            )
            .await?;
        let profile = match profile_row {
            Some(row) => Some(self.detail(&row, requested).await?),
            None => None,
        };
        #[derive(Deserialize)]
        struct D { published_at: i64 }
        let dates: Vec<D> = self
            .all(
                "SELECT published_at FROM documents WHERE owner_id = ?1 AND document_kind = 'article' AND status = 'published' AND visibility = 'public' AND published_at IS NOT NULL ORDER BY published_at",
                vec![jstr(owner_id)],
            )
            .await?;
        Ok(PublicUserProfile {
            owner_id: owner_id.to_owned(),
            profile,
            published_article_dates: dates.into_iter().map(|d| d.published_at).collect(),
        })
    }

    /// 每次阅读直接落库（替代原来的内存 5s 批量）。同一文档同一秒内的多次读取仍会累加。
    pub async fn record_view(&self, document_id: &str) -> Result<()> {
        let updated_at = now();
        let day = chrono::DateTime::from_timestamp(updated_at, 0)
            .map(|dt| dt.format("%Y-%m-%d").to_string())
            .unwrap_or_else(|| "1970-01-01".to_owned());
        self.run(
            "INSERT INTO document_view_stats(document_id, views_total, views_human, views_unique_human, updated_at) SELECT ?1, 1, 0, 0, ?2 WHERE EXISTS (SELECT 1 FROM documents WHERE id = ?1) ON CONFLICT(document_id) DO UPDATE SET views_total = views_total + 1, updated_at = excluded.updated_at",
            vec![jstr(document_id), JsValue::from_f64(updated_at as f64)],
        )
        .await?;
        self.run(
            "INSERT INTO document_view_daily(document_id, day, views_total, views_human, views_unique_human) SELECT ?1, ?2, 1, 0, 0 WHERE EXISTS (SELECT 1 FROM documents WHERE id = ?1) ON CONFLICT(document_id, day) DO UPDATE SET views_total = views_total + 1",
            vec![jstr(document_id), jstr(&day)],
        )
        .await?;
        Ok(())
    }

    pub async fn record_metric(&self, route: &str, method: &str, status: u16, duration_ms: f64) -> Result<()> {
        let id = uuid::Uuid::new_v4().to_string();
        self.run(
            "INSERT INTO request_metrics(id, route, method, status, duration_ms, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            vec![
                jstr(&id),
                jstr(route),
                jstr(method),
                JsValue::from_f64(f64::from(status)),
                JsValue::from_f64(duration_ms),
                JsValue::from_f64(now() as f64),
            ],
        )
        .await?;
        Ok(())
    }

    pub async fn route_performance(&self) -> Result<Value> {
        #[derive(Deserialize)]
        struct P {
            route: String,
            requests: i64,
            avg_ms: f64,
            p50_ms: f64,
            p95_ms: f64,
            errors: i64,
        }
        let rows: Vec<P> = self
            .all(
                "WITH windowed AS (
                    SELECT route, status, duration_ms,
                           ROW_NUMBER() OVER (PARTITION BY route ORDER BY duration_ms) AS rn,
                           COUNT(*) OVER (PARTITION BY route) AS total
                    FROM request_metrics WHERE created_at >= ?1
                 )
                 SELECT route,
                        COUNT(*) AS requests,
                        AVG(duration_ms) AS avg_ms,
                        MAX(CASE WHEN rn = (total + 1) / 2 THEN duration_ms END) AS p50_ms,
                        MAX(CASE WHEN rn = (total * 95 + 99) / 100 THEN duration_ms END) AS p95_ms,
                        SUM(CASE WHEN status >= 400 THEN 1 ELSE 0 END) AS errors
                 FROM windowed GROUP BY route ORDER BY requests DESC LIMIT 40",
                vec![JsValue::from_f64((now() - 86_400) as f64)],
            )
            .await?;
        Ok(serde_json::json!({
            "window_seconds": 86400,
            "routes": rows.into_iter().map(|r| serde_json::json!({
                "route": r.route,
                "requests": r.requests,
                "avg_ms": r.avg_ms,
                "p50_ms": r.p50_ms,
                "p95_ms": r.p95_ms,
                "errors": r.errors,
            })).collect::<Vec<_>>()
        }))
    }
}

impl Db {
    async fn raw_user_ai_settings(
        &self,
        user_id: &str,
    ) -> Result<(String, String, AiTaskModels, String)> {
        #[derive(Deserialize)]
        struct Row {
            model: String,
            image_model: String,
            #[serde(default)]
            task_models_json: String,
            api_key: String,
        }
        let row: Option<Row> = self
            .first(
                "SELECT model, image_model, task_models_json, api_key FROM user_ai_settings WHERE user_id = ?1",
                vec![jstr(user_id)],
            )
            .await?;
        Ok(match row {
            Some(row) => {
                let task_models = serde_json::from_str::<AiTaskModels>(&row.task_models_json)
                    .unwrap_or_default()
                    .normalized();
                (row.model, row.image_model, task_models, row.api_key)
            }
            None => (
                String::new(),
                String::new(),
                AiTaskModels::default(),
                String::new(),
            ),
        })
    }

    pub async fn user_ai_config(&self, user_id: &str) -> Result<Option<crate::ai::AiConfig>> {
        let (model, image_model, task_models, api_key) = self.raw_user_ai_settings(user_id).await?;
        let api_key = api_key.trim();
        if api_key.is_empty() {
            return Ok(None);
        }
        Ok(Some(crate::ai::AiConfig {
            model: crate::ai::effective_text_model(&model),
            image_model: crate::ai::effective_image_model(&image_model),
            task_models,
            api_key: api_key.to_owned(),
        }))
    }

    pub async fn user_ai_configuration(&self, user_id: &str) -> Result<AiConfiguration> {
        let (model, image_model, task_models, api_key) = self.raw_user_ai_settings(user_id).await?;
        Ok(AiConfiguration {
            model: crate::ai::effective_text_model(&model),
            image_model: crate::ai::effective_image_model(&image_model),
            task_models,
            configured: !api_key.trim().is_empty(),
        })
    }

    pub async fn user_ai_api_key(&self, user_id: &str) -> Result<Option<String>> {
        let (_, _, _, api_key) = self.raw_user_ai_settings(user_id).await?;
        let trimmed = api_key.trim();
        Ok((!trimmed.is_empty()).then(|| trimmed.to_owned()))
    }

    pub async fn save_user_ai_config(
        &self,
        user_id: &str,
        model: &str,
        image_model: &str,
        task_models: &AiTaskModels,
        api_key: Option<&str>,
        clear_api_key: bool,
    ) -> Result<AiConfiguration> {
        let existing_key = self.user_ai_api_key(user_id).await?.unwrap_or_default();
        let next_key = if clear_api_key {
            String::new()
        } else if let Some(key) = api_key.map(str::trim).filter(|v| !v.is_empty()) {
            key.to_owned()
        } else {
            existing_key
        };
        let model = crate::ai::effective_text_model(model);
        let image_model = crate::ai::effective_image_model(image_model);
        let task_models_json =
            serde_json::to_string(&task_models.normalized()).unwrap_or_else(|_| "{}".to_owned());
        self.run(
            "INSERT INTO user_ai_settings(user_id, model, image_model, task_models_json, api_key, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT(user_id) DO UPDATE SET model = ?2, image_model = ?3, task_models_json = ?4, api_key = ?5, updated_at = ?6",
            vec![
                jstr(user_id),
                jstr(&model),
                jstr(&image_model),
                jstr(&task_models_json),
                jstr(&next_key),
                JsValue::from_f64(now() as f64),
            ],
        )
        .await?;
        self.user_ai_configuration(user_id).await
    }

    pub async fn list_ai_requests(&self) -> Result<Vec<AiRequest>> {
        self.all(
            "SELECT r.id, r.document_id, COALESCE(d.published_title, d.title, '') AS document_title, r.source_revision_id, r.task, r.target_language, r.status, r.result_summary, r.error, r.openai_lb_request_id, r.created_at, r.started_at, r.completed_at FROM ai_requests r LEFT JOIN documents d ON d.id = r.document_id ORDER BY r.created_at DESC, r.id DESC LIMIT 200",
            vec![],
        )
        .await
    }

    pub async fn start_retry_ai_request(&self, id: &str) -> Result<bool> {
        let now_ts = now();
        let stale_before = now_ts.saturating_sub(STALE_RUNNING_SECONDS);
        let changed = self.run(
            "UPDATE ai_requests SET status = 'running', result_summary = NULL, error = NULL, openai_lb_request_id = NULL, started_at = ?2, completed_at = NULL WHERE id = ?1 AND (status IN ('failed', 'queued') OR (status = 'running' AND COALESCE(started_at, 0) < ?3))",
            vec![
                jstr(id),
                JsValue::from_f64(now_ts as f64),
                JsValue::from_f64(stale_before as f64),
            ],
        )
        .await?;
        Ok(changed == 1)
    }

    pub async fn record_ai_run(
        &self,
        document_id: &str,
        source_revision_id: &str,
        task: &str,
        output: &str,
        proposed_content: Option<&str>,
    ) -> Result<AiRun> {
        let run = AiRun {
            id: uuid::Uuid::new_v4().to_string(),
            document_id: document_id.to_owned(),
            source_revision_id: source_revision_id.to_owned(),
            task: task.to_owned(),
            output: output.to_owned(),
            proposed_content: proposed_content.map(str::to_owned),
            created_at: now(),
        };
        self.run(
            "INSERT INTO ai_runs(id, document_id, source_revision_id, task, output, proposed_content, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            vec![
                jstr(&run.id),
                jstr(&run.document_id),
                jstr(&run.source_revision_id),
                jstr(&run.task),
                jstr(&run.output),
                run.proposed_content.as_deref().map_or(JsValue::NULL, jstr),
                JsValue::from_f64(run.created_at as f64),
            ],
        )
        .await?;
        Ok(run)
    }

    /// Atomically acquire a direct in-flight execution slot (`status = 'running'`)
    /// for `(document_id, revision_id, task, language)`. Returns `Some(request_id)`
    /// only to the single caller that should invoke the upstream LLM.
    pub async fn start_ai_request(
        &self,
        document_id: &str,
        revision_id: &str,
        task: &str,
        language: &str,
    ) -> Result<Option<String>> {
        #[derive(Deserialize)]
        struct IdRow {
            id: String,
        }
        let now_ts = now();
        let stale_before = now_ts.saturating_sub(STALE_RUNNING_SECONDS);
        let rows: Vec<IdRow> = self
            .all(
                "INSERT INTO ai_requests(id, document_id, source_revision_id, task, target_language, status, created_at, started_at) VALUES (?1, ?2, ?3, ?4, ?5, 'running', ?6, ?6) ON CONFLICT(document_id, source_revision_id, task, target_language) DO UPDATE SET status = 'running', result_summary = NULL, error = NULL, openai_lb_request_id = NULL, started_at = ?6, completed_at = NULL WHERE ai_requests.status IN ('failed', 'queued') OR (ai_requests.status = 'running' AND COALESCE(ai_requests.started_at, 0) < ?7) RETURNING id",
                vec![
                    jstr(&uuid::Uuid::new_v4().to_string()),
                    jstr(document_id),
                    jstr(revision_id),
                    jstr(task),
                    jstr(language),
                    JsValue::from_f64(now_ts as f64),
                    JsValue::from_f64(stale_before as f64),
                ],
            )
            .await?;
        Ok(rows.into_iter().next().map(|row| row.id))
    }

    /// Trigger a direct on-demand translation for a published document if AI is configured
    /// and no translation call is already running or succeeded for the published revision.
    pub async fn start_translation_for_document(
        &self,
        document_id: &str,
        target_language: &str,
    ) -> Result<Option<String>> {
        let target = target_language.trim();
        if target.is_empty() {
            return Ok(None);
        }
        #[derive(Deserialize)]
        struct PubRow {
            owner_id: String,
            published_revision_id: Option<String>,
            published_source_language: Option<String>,
        }
        let Some(row): Option<PubRow> = self
            .first(
                "SELECT owner_id, published_revision_id, published_source_language FROM documents WHERE id = ?1 AND status = 'published'",
                vec![jstr(document_id)],
            )
            .await?
        else {
            return Ok(None);
        };
        if self.user_ai_config(&row.owner_id).await?.is_none() {
            return Ok(None);
        }
        let Some(revision_id) = row.published_revision_id else {
            return Ok(None);
        };
        let source_lang = row.published_source_language.as_deref().unwrap_or("und");
        if source_lang == "und" || source_lang == target {
            return Ok(None);
        }
        let has_translation = self.translation(document_id, &revision_id, target).await?.is_some();
        let has_metadata = self.metadata_exists(document_id, &revision_id, target).await?;
        if has_translation && has_metadata {
            return Ok(None);
        }
        self.start_ai_request(document_id, &revision_id, "translate", target).await
    }

    pub async fn ai_request(&self, id: &str) -> Result<Option<AiRequest>> {
        self.first(
            "SELECT id, document_id, COALESCE((SELECT COALESCE(published_title, title) FROM documents WHERE id = ai_requests.document_id), '') AS document_title, source_revision_id, task, target_language, status, result_summary, error, openai_lb_request_id, created_at, started_at, completed_at FROM ai_requests WHERE id = ?1",
            vec![jstr(id)],
        )
        .await
    }

    pub async fn complete_ai_request(&self, id: &str, summary: &str, request_id: Option<&str>) -> Result<()> {
        self.run(
            "UPDATE ai_requests SET status = 'succeeded', result_summary = ?2, openai_lb_request_id = ?3, completed_at = ?4 WHERE id = ?1",
            vec![
                jstr(id),
                jstr(summary),
                request_id.map_or(JsValue::NULL, jstr),
                JsValue::from_f64(now() as f64),
            ],
        )
        .await?;
        Ok(())
    }

    pub async fn fail_ai_request(&self, id: &str, error: &str, request_id: Option<&str>) -> Result<()> {
        let error: String = error.chars().take(800).collect();
        self.run(
            "UPDATE ai_requests SET status = 'failed', error = ?2, openai_lb_request_id = ?3, completed_at = ?4 WHERE id = ?1",
            vec![
                jstr(id),
                jstr(&error),
                request_id.map_or(JsValue::NULL, jstr),
                JsValue::from_f64(now() as f64),
            ],
        )
        .await?;
        Ok(())
    }

    pub async fn published_revision(&self, document_id: &str, revision_id: &str) -> Result<Option<AiDocument>> {
        self.first(
            "SELECT d.owner_id AS owner_id, COALESCE(d.published_title, d.title) AS title, r.content AS content, COALESCE(d.published_source_language, d.source_language, 'und') AS source_language FROM documents d JOIN document_revisions r ON r.id = ?2 WHERE d.id = ?1 AND d.published_revision_id = ?2",
            vec![jstr(document_id), jstr(revision_id)],
        )
        .await
    }

    pub async fn source_metadata_json(&self, document_id: &str, revision_id: &str, language: &str) -> Result<Option<String>> {
        if let Some(json) = self.metadata_json(document_id, revision_id, language).await? {
            return Ok(Some(json));
        }
        #[derive(Deserialize)]
        struct M { metadata_json: String }
        let row: Option<M> = self
            .first(
                "SELECT metadata_json FROM document_metadata WHERE document_id = ?1 AND source_revision_id = ?2 ORDER BY published_at DESC LIMIT 1",
                vec![jstr(document_id), jstr(revision_id)],
            )
            .await?;
        Ok(row.map(|m| m.metadata_json))
    }

    async fn latest_metadata_request_state(&self, document_id: &str, revision_id: &str) -> Result<(Option<String>, Option<String>)> {
        #[derive(Deserialize)]
        struct R {
            status: String,
            error: Option<String>,
            started_at: Option<i64>,
        }
        let row: Option<R> = self
            .first(
                "SELECT status, error, started_at FROM ai_requests WHERE document_id = ?1 AND source_revision_id = ?2 AND task = 'metadata' AND target_language = '' ORDER BY created_at DESC LIMIT 1",
                vec![jstr(document_id), jstr(revision_id)],
            )
            .await?;
        let stale_before = now().saturating_sub(STALE_RUNNING_SECONDS);
        Ok(match row {
            Some(r) if r.status == "running" && r.started_at.unwrap_or(0) >= stale_before => {
                (Some("running".to_owned()), None)
            }
            Some(r) if r.status == "running" => (
                Some("failed".to_owned()),
                Some("AI 请求执行超时未完成，请点击重新生成".to_owned()),
            ),
            Some(r) if r.status == "failed" => (Some("failed".to_owned()), r.error),
            _ => (None, None),
        })
    }

    pub async fn apply_ai_metadata(&self, document_id: &str, revision_id: &str, language: &str, metadata_json: &str) -> Result<bool> {
        let changed = self.run(
            "UPDATE documents SET source_language = ?3, published_source_language = ?3, metadata_json = ?4, updated_at = ?5 WHERE id = ?1 AND published_revision_id = ?2",
            vec![jstr(document_id), jstr(revision_id), jstr(language), jstr(metadata_json), JsValue::from_f64(now() as f64)],
        )
        .await?;
        if changed == 0 { return Ok(false); }
        self.run(
            "INSERT INTO document_metadata(document_id, language, source_revision_id, metadata_json, published_at) VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT(document_id, language) DO UPDATE SET source_revision_id = ?3, metadata_json = ?4, published_at = ?5",
            vec![jstr(document_id), jstr(language), jstr(revision_id), jstr(metadata_json), JsValue::from_f64(now() as f64)],
        )
        .await?;
        Ok(true)
    }

    pub async fn apply_ai_translation(&self, document_id: &str, revision_id: &str, language: &str, title: &str, content: &str, metadata_json: &str) -> Result<bool> {
        #[derive(Deserialize)]
        struct R { published_revision_id: Option<String> }
        let row: Option<R> = self
            .first("SELECT published_revision_id FROM documents WHERE id = ?1", vec![jstr(document_id)])
            .await?;
        if row.and_then(|r| r.published_revision_id).as_deref() != Some(revision_id) {
            return Ok(false);
        }
        let now_ts = now();
        self.run(
            "INSERT INTO document_translations(document_id, language, source_revision_id, title, content, published_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT(document_id, language) DO UPDATE SET source_revision_id = ?3, title = ?4, content = ?5, published_at = ?6",
            vec![jstr(document_id), jstr(language), jstr(revision_id), jstr(title), jstr(content), JsValue::from_f64(now_ts as f64)],
        )
        .await?;
        self.run(
            "INSERT INTO document_metadata(document_id, language, source_revision_id, metadata_json, published_at) VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT(document_id, language) DO UPDATE SET source_revision_id = ?3, metadata_json = ?4, published_at = ?5",
            vec![jstr(document_id), jstr(language), jstr(revision_id), jstr(metadata_json), JsValue::from_f64(now_ts as f64)],
        )
        .await?;
        Ok(true)
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct AiDocument {
    #[serde(default)]
    pub owner_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub source_language: String,
}

pub fn metadata_from_json(value: &str) -> PublishedMetadata {
    serde_json::from_str(value).unwrap_or_default()
}

#[derive(Deserialize)]
pub struct DocRow {
    pub id: String,
    pub owner_id: String,
    pub title: String,
    pub source_language: String,
    pub status: String,
    pub document_kind: String,
    pub metadata_json: String,
    pub current_revision_id: String,
    pub published_revision_id: Option<String>,
    pub published_source_language: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub parent_id: Option<String>,
    pub sort_key: String,
}

const DOC_COLUMNS: &str = "d.id, d.owner_id, d.title, d.source_language, d.status, d.document_kind, d.metadata_json, d.current_revision_id, d.published_revision_id, d.published_source_language, d.created_at, d.updated_at, d.parent_id, d.sort_key";

pub fn document_from_row(row: DocRow) -> Document {
    Document {
        id: row.id,
        owner_id: row.owner_id,
        title: row.title,
        source_language: row.source_language,
        status: row.status,
        kind: row.document_kind,
        visibility: String::new(),
        metadata: metadata_json_value(&row.metadata_json),
        current_revision_id: row.current_revision_id,
        published_revision_id: row.published_revision_id,
        published_source_language: row.published_source_language,
        created_at: row.created_at,
        updated_at: row.updated_at,
        parent_id: row.parent_id,
        sort_key: row.sort_key,
    }
}

pub fn metadata_json_value(value: &str) -> Value {
    serde_json::from_str(value).unwrap_or(Value::Object(Default::default()))
}

fn frac(value: &str) -> Option<fractional_index::FractionalIndex> {
    fractional_index::FractionalIndex::from_string(value).ok()
}

impl Db {
    async fn one<T: for<'a> Deserialize<'a>>(&self, sql: &str, params: Vec<JsValue>) -> Result<Option<T>> {
        self.first(sql, params).await
    }

    pub async fn root_user_id(&self) -> Result<Option<String>> {
        #[derive(Deserialize)]
        struct V { value: String }
        let row: Option<V> = self.first("SELECT value FROM app_meta WHERE key = 'root_user_id'", vec![]).await?;
        Ok(row.map(|r| r.value))
    }

    pub async fn initialize_root_user(&self, user_id: &str) -> Result<bool> {
        let changed = self.run(
            "INSERT INTO app_meta(key, value) VALUES ('root_user_id', ?1) ON CONFLICT(key) DO NOTHING",
            vec![jstr(user_id)],
        ).await?;
        Ok(changed == 1)
    }

    pub async fn authenticate_api_key(&self, user_id: &str, secret_hash: &str) -> Result<bool> {
        #[derive(Deserialize)]
        struct Id { id: String }
        let row: Option<Id> = self
            .first(
                "SELECT id FROM api_keys WHERE user_id = ?1 AND secret_hash = ?2 AND revoked_at IS NULL",
                vec![jstr(user_id), jstr(secret_hash)],
            )
            .await?;
        let Some(row) = row else { return Ok(false) };
        self.run(
            "UPDATE api_keys SET last_used_at = ?2 WHERE id = ?1",
            vec![jstr(&row.id), JsValue::from_f64(now() as f64)],
        )
        .await?;
        Ok(true)
    }

    pub async fn create_api_key(&self, user_id: &str, label: &str, prefix: &str, secret_hash: &str) -> Result<ApiKey> {
        let key = ApiKey { id: uuid::Uuid::new_v4().to_string(), label: label.to_owned(), prefix: prefix.to_owned(), created_at: now(), last_used_at: None };
        self.run(
            "INSERT INTO api_keys(id, user_id, label, prefix, secret_hash, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            vec![jstr(&key.id), jstr(user_id), jstr(&key.label), jstr(&key.prefix), jstr(secret_hash), JsValue::from_f64(key.created_at as f64)],
        )
        .await?;
        Ok(key)
    }

    pub async fn list_api_keys(&self, user_id: &str) -> Result<Vec<ApiKey>> {
        self.all(
            "SELECT id, label, prefix, created_at, last_used_at FROM api_keys WHERE user_id = ?1 AND revoked_at IS NULL ORDER BY created_at DESC, id DESC",
            vec![jstr(user_id)],
        )
        .await
    }

    pub async fn revoke_api_key(&self, user_id: &str, id: &str) -> Result<bool> {
        let changed = self
            .run(
                "UPDATE api_keys SET revoked_at = ?3 WHERE id = ?1 AND user_id = ?2 AND revoked_at IS NULL",
                vec![jstr(id), jstr(user_id), JsValue::from_f64(now() as f64)],
            )
            .await?;
        Ok(changed == 1)
    }

    pub async fn list_cybion_thread_token_scopes(&self, user_id: &str) -> Result<Vec<(String, i64)>> {
        #[derive(Deserialize)]
        struct ScopeRow {
            scope: String,
            updated_at: i64,
        }
        let rows: Vec<ScopeRow> = self
            .all(
                "SELECT scope, updated_at FROM cybion_thread_token_scopes WHERE user_id = ?1",
                vec![jstr(user_id)],
            )
            .await?;
        Ok(rows.into_iter().map(|r| (r.scope, r.updated_at)).collect())
    }

    pub async fn has_any_cybion_thread_token_scope(&self, user_id: &str) -> Result<bool> {
        #[derive(Deserialize)]
        struct ExistsRow {
            present: i64,
        }
        let row: Option<ExistsRow> = self
            .first(
                "SELECT 1 AS present FROM cybion_thread_token_scopes WHERE user_id = ?1 LIMIT 1",
                vec![jstr(user_id)],
            )
            .await?;
        Ok(row.is_some_and(|r| r.present == 1))
    }

    pub async fn has_cybion_thread_token_scope(&self, user_id: &str, scope: &str) -> Result<bool> {
        #[derive(Deserialize)]
        struct ExistsRow {
            present: i64,
        }
        let row: Option<ExistsRow> = self
            .first(
                "SELECT 1 AS present FROM cybion_thread_token_scopes WHERE user_id = ?1 AND scope = ?2 LIMIT 1",
                vec![jstr(user_id), jstr(scope)],
            )
            .await?;
        Ok(row.is_some_and(|r| r.present == 1))
    }

    pub async fn save_cybion_thread_token_scopes(
        &self,
        user_id: &str,
        scopes: &[String],
    ) -> Result<()> {
        let updated_at = now();
        let mut statements = Vec::with_capacity(scopes.len() + 1);
        statements.push(
            self.d1
                .prepare("DELETE FROM cybion_thread_token_scopes WHERE user_id = ?1")
                .bind(&[jstr(user_id)])?,
        );
        for scope in scopes {
            statements.push(
                self.d1
                    .prepare(
                        "INSERT INTO cybion_thread_token_scopes(user_id, scope, updated_at) VALUES (?1, ?2, ?3)",
                    )
                    .bind(&[jstr(user_id), jstr(scope), JsValue::from_f64(updated_at as f64)])?,
            );
        }
        self.d1.batch(statements).await?;
        Ok(())
    }

    pub async fn list_documents(&self, owner_id: &str) -> Result<Vec<Document>> {
        let sql = format!("SELECT {DOC_COLUMNS} FROM documents d WHERE d.owner_id = ?1 ORDER BY d.updated_at DESC, d.id DESC");
        let rows: Vec<DocRow> = self.all(&sql, vec![jstr(owner_id)]).await?;
        Ok(rows.into_iter().map(|row| {
            let visibility = visibility_of(&row.status);
            let mut document = document_from_row(row);
            document.visibility = visibility;
            document
        }).collect())
    }

    pub async fn get_document(&self, id: &str) -> Result<Option<DocumentDetail>> {
        let sql = format!("SELECT {DOC_COLUMNS}, d.visibility AS visibility_col, r.id AS revision_id, r.document_id AS revision_document_id, r.content AS revision_content, r.message AS revision_message, r.author_id AS revision_author_id, r.created_at AS revision_created_at FROM documents d JOIN document_revisions r ON r.id = d.current_revision_id AND r.document_id = d.id WHERE d.id = ?1");
        #[derive(Deserialize)]
        struct DetailRow {
            #[serde(flatten)]
            doc: DocRow,
            visibility_col: String,
            revision_id: String,
            revision_document_id: String,
            revision_content: String,
            revision_message: String,
            revision_author_id: String,
            revision_created_at: i64,
        }
        let row: Option<DetailRow> = self.first(&sql, vec![jstr(id)]).await?;
        let Some(row) = row else { return Ok(None) };
        let mut document = document_from_row(row.doc);
        document.visibility = row.visibility_col;
        let is_metadata_empty = |v: &Value| {
            serde_json::from_value::<PublishedMetadata>(v.clone())
                .map(|m| m.is_empty())
                .unwrap_or(true)
        };
        if is_metadata_empty(&document.metadata) {
            if let Some(published_rev) = document.published_revision_id.as_deref() {
                let lang = document
                    .published_source_language
                    .as_deref()
                    .unwrap_or(&document.source_language);
                if let Some(json) = self.source_metadata_json(id, published_rev, lang).await? {
                    let parsed = metadata_json_value(&json);
                    if !is_metadata_empty(&parsed) {
                        document.metadata = parsed;
                    }
                }
            }
        }
        let (metadata_status, metadata_error) = if is_metadata_empty(&document.metadata) {
            if let Some(published_rev) = document.published_revision_id.as_deref() {
                self.latest_metadata_request_state(id, published_rev).await?
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };
        let descendant_count = self.count_descendants(id).await?;
        Ok(Some(DocumentDetail {
            document,
            revision: DocumentRevision {
                id: row.revision_id,
                document_id: row.revision_document_id,
                content: row.revision_content,
                message: row.revision_message,
                author_id: row.revision_author_id,
                created_at: row.revision_created_at,
            },
            descendant_count,
            metadata_status,
            metadata_error,
        }))
    }

    async fn count_descendants(&self, document_id: &str) -> Result<i64> {
        #[derive(Deserialize)]
        struct N { n: i64 }
        let row: Option<N> = self
            .first(
                "WITH RECURSIVE subtree(id) AS (SELECT id FROM documents WHERE parent_id = ?1 UNION ALL SELECT d.id FROM documents d JOIN subtree s ON d.parent_id = s.id) SELECT COUNT(*) AS n FROM subtree",
                vec![jstr(document_id)],
            )
            .await?;
        Ok(row.map(|r| r.n).unwrap_or(0))
    }

    async fn is_descendant(&self, document_id: &str, candidate_id: &str) -> Result<bool> {
        #[derive(Deserialize)]
        struct E { e: i64 }
        let row: Option<E> = self
            .first(
                "WITH RECURSIVE subtree(id) AS (SELECT id FROM documents WHERE id = ?1 UNION ALL SELECT d.id FROM documents d JOIN subtree s ON d.parent_id = s.id) SELECT EXISTS(SELECT 1 FROM subtree WHERE id = ?2) AS e",
                vec![jstr(document_id), jstr(candidate_id)],
            )
            .await?;
        Ok(row.map(|r| r.e == 1).unwrap_or(false))
    }

    async fn append_sort_key(&self, owner_id: &str, parent_id: Option<&str>) -> Result<String> {
        #[derive(Deserialize)]
        struct K { sort_key: String }
        let row: Option<K> = self
            .first(
                "SELECT sort_key FROM documents WHERE owner_id = ?1 AND parent_id IS ?2 AND sort_key != '' ORDER BY sort_key DESC LIMIT 1",
                vec![jstr(owner_id), parent_id.map_or(JsValue::NULL, jstr)],
            )
            .await?;
        Ok(match row.and_then(|r| frac(&r.sort_key)) {
            Some(key) => fractional_index::FractionalIndex::new_after(&key).to_string(),
            None => fractional_index::FractionalIndex::default().to_string(),
        })
    }

    pub async fn profile_document(&self, owner_id: &str) -> Result<DocumentDetail> {
        #[derive(Deserialize)]
        struct Id { id: String }
        let existing: Option<Id> = self.first("SELECT id FROM documents WHERE owner_id = ?1 AND document_kind = 'profile'", vec![jstr(owner_id)]).await?;
        if let Some(existing) = existing {
            if let Some(detail) = self.get_document(&existing.id).await? {
                return Ok(detail);
            }
        }
        let now_ts = now();
        let document_id = uuid::Uuid::new_v4().to_string();
        let revision_id = uuid::Uuid::new_v4().to_string();
        let sort_key = self.append_sort_key(owner_id, None).await?;
        self.run(
            "INSERT INTO documents(id, owner_id, title, source_language, status, visibility, document_kind, parent_id, sort_key, metadata_json, current_revision_id, published_revision_id, published_source_language, created_at, updated_at) VALUES (?1, ?2, 'Profile', 'und', 'draft', 'private', 'profile', NULL, ?3, '{}', ?4, NULL, NULL, ?5, ?6)",
            vec![jstr(&document_id), jstr(owner_id), jstr(&sort_key), jstr(&revision_id), JsValue::from_f64(now_ts as f64), JsValue::from_f64(now_ts as f64)],
        ).await?;
        self.run(
            "INSERT INTO document_revisions(id, document_id, content, message, author_id, created_at) VALUES (?1, ?2, '', 'Created profile document', ?3, ?4)",
            vec![jstr(&revision_id), jstr(&document_id), jstr(owner_id), JsValue::from_f64(now_ts as f64)],
        ).await?;
        self.get_document(&document_id).await?.ok_or_else(|| Error::RustError("profile document missing".to_owned()))
    }

    pub async fn create_document(&self, input: &NewDocument<'_>) -> Result<Option<DocumentDetail>> {
        if let Some(parent_id) = input.parent_id {
            #[derive(Deserialize)]
            struct P { owner_id: String, document_kind: String }
            let parent: Option<P> = self
                .first("SELECT owner_id, document_kind FROM documents WHERE id = ?1", vec![jstr(parent_id)])
                .await?;
            match parent {
                Some(p) if p.owner_id == input.author_id && p.document_kind == "article" => {}
                _ => return Ok(None),
            }
        }
        let now_ts = now();
        let document_id = uuid::Uuid::new_v4().to_string();
        let revision_id = uuid::Uuid::new_v4().to_string();
        let sort_key = self.append_sort_key(input.author_id, input.parent_id).await?;
        self.run(
            "INSERT INTO documents(id, owner_id, title, source_language, status, visibility, document_kind, parent_id, sort_key, metadata_json, current_revision_id, published_revision_id, published_source_language, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, 'draft', 'private', 'article', ?5, ?6, '{}', ?7, NULL, NULL, ?8, ?9)",
            vec![jstr(&document_id), jstr(input.author_id), jstr(input.title), jstr(input.source_language), input.parent_id.map_or(JsValue::NULL, jstr), jstr(&sort_key), jstr(&revision_id), JsValue::from_f64(now_ts as f64), JsValue::from_f64(now_ts as f64)],
        )
        .await?;
        self.run(
            "INSERT INTO document_revisions(id, document_id, content, message, author_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            vec![jstr(&revision_id), jstr(&document_id), jstr(input.content), jstr(input.message), jstr(input.author_id), JsValue::from_f64(now_ts as f64)],
        )
        .await?;
        self.get_document(&document_id).await
    }

    pub async fn save_document(&self, input: &DocumentSave<'_>) -> Result<Option<DocumentDetail>> {
        const AUTOSAVE_COALESCE_WINDOW_SECS: i64 = 300;
        let Some(existing) = self.get_document(input.id).await? else { return Ok(None) };
        if input.autosave
            && existing.document.title == input.title
            && existing.document.source_language == input.source_language
            && existing.document.metadata == *input.metadata
            && existing.revision.content == input.content
        {
            return Ok(Some(existing));
        }
        let now_ts = now();
        let can_coalesce_candidate = input.autosave
            && existing.document.published_revision_id.as_deref()
                != Some(existing.revision.id.as_str())
            && existing.revision.message == crate::models::AUTOSAVE_REVISION_MESSAGE
            && existing.revision.author_id == input.author_id
            && now_ts.saturating_sub(existing.revision.created_at) <= AUTOSAVE_COALESCE_WINDOW_SECS;
        let referenced_by_ai = if can_coalesce_candidate {
            #[derive(Deserialize)]
            struct RefRow {
                referenced: i64,
            }
            let row: Option<RefRow> = self
                .first(
                    "SELECT (EXISTS(SELECT 1 FROM ai_runs WHERE source_revision_id = ?1) OR EXISTS(SELECT 1 FROM ai_requests WHERE source_revision_id = ?1)) AS referenced",
                    vec![jstr(&existing.revision.id)],
                )
                .await?;
            row.map(|r| r.referenced != 0).unwrap_or(true)
        } else {
            true
        };
        if can_coalesce_candidate && !referenced_by_ai {
            self.run(
                "UPDATE document_revisions SET content = ?2, created_at = ?3 WHERE id = ?1",
                vec![jstr(&existing.revision.id), jstr(input.content), JsValue::from_f64(now_ts as f64)],
            )
            .await?;
            self.run(
                "UPDATE documents SET title = ?2, source_language = ?3, metadata_json = ?4, updated_at = ?5 WHERE id = ?1",
                vec![jstr(input.id), jstr(input.title), jstr(input.source_language), jstr(&input.metadata.to_string()), JsValue::from_f64(now_ts as f64)],
            )
            .await?;
        } else {
            let revision_id = uuid::Uuid::new_v4().to_string();
            let message = if input.autosave && input.message == "Saved document" {
                crate::models::AUTOSAVE_REVISION_MESSAGE
            } else {
                input.message
            };
            self.run(
                "INSERT INTO document_revisions(id, document_id, content, message, author_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                vec![jstr(&revision_id), jstr(input.id), jstr(input.content), jstr(message), jstr(input.author_id), JsValue::from_f64(now_ts as f64)],
            )
            .await?;
            self.run(
                "UPDATE documents SET title = ?2, source_language = ?3, metadata_json = ?4, current_revision_id = ?5, updated_at = ?6 WHERE id = ?1",
                vec![jstr(input.id), jstr(input.title), jstr(input.source_language), jstr(&input.metadata.to_string()), jstr(&revision_id), JsValue::from_f64(now_ts as f64)],
            )
            .await?;
        }
        if !input.autosave && existing.document.status == "published" && *input.metadata != existing.document.metadata {
            if let Some(published_rev) = existing.document.published_revision_id.as_deref() {
                if let Ok(parsed_meta) = serde_json::from_value::<PublishedMetadata>(input.metadata.clone()) {
                    if !parsed_meta.is_empty() {
                        let effective_lang = crate::ai::normalize_language(&parsed_meta.inferred_lang)
                            .or_else(|| existing.document.published_source_language.as_deref().and_then(crate::ai::normalize_language))
                            .or_else(|| crate::ai::normalize_language(input.source_language))
                            .unwrap_or_else(|| {
                                existing
                                    .document
                                    .published_source_language
                                    .clone()
                                    .unwrap_or_else(|| "und".to_owned())
                            });
                        let meta_str = input.metadata.to_string();
                        let _ = self
                            .run(
                                "INSERT INTO document_metadata(document_id, language, source_revision_id, metadata_json, published_at) VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT(document_id, language) DO UPDATE SET source_revision_id = ?3, metadata_json = ?4, published_at = ?5",
                                vec![jstr(input.id), jstr(&effective_lang), jstr(published_rev), jstr(&meta_str), JsValue::from_f64(now_ts as f64)],
                            )
                            .await;
                        if existing.document.published_source_language.as_deref() == Some("und") && effective_lang != "und" {
                            let _ = self
                                .run(
                                    "UPDATE documents SET source_language = ?2, published_source_language = ?2 WHERE id = ?1",
                                    vec![jstr(input.id), jstr(&effective_lang)],
                                )
                                .await;
                        }
                        let _ = self
                            .run(
                                "UPDATE ai_requests SET status = 'succeeded', result_summary = '已应用元数据', error = NULL, completed_at = ?3 WHERE document_id = ?1 AND source_revision_id = ?2 AND task = 'metadata' AND target_language = '' AND status != 'succeeded'",
                                vec![jstr(input.id), jstr(published_rev), JsValue::from_f64(now_ts as f64)],
                            )
                            .await;
                    }
                }
            }
        }
        let mut detail = self.get_document(input.id).await?.unwrap_or_else(|| existing.clone());
        detail.descendant_count = existing.descendant_count;
        Ok(Some(detail))
    }

    pub async fn unpublish_document(&self, id: &str) -> Result<Option<Document>> {
        let now_ts = now();
        let changed = self
            .run(
                "UPDATE documents SET status = 'draft', published_revision_id = NULL, updated_at = ?2 WHERE id = ?1",
                vec![jstr(id), JsValue::from_f64(now_ts as f64)],
            )
            .await?;
        if changed == 0 {
            return Ok(None);
        }
        Ok(self.get_document(id).await?.map(|d| d.document))
    }

    pub async fn set_document_visibility(&self, id: &str, visibility: &str) -> Result<Option<Document>> {
        let now_ts = now();
        let changed = self
            .run(
                "UPDATE documents SET visibility = ?2, updated_at = ?3 WHERE id = ?1 AND status = 'published'",
                vec![jstr(id), jstr(visibility), JsValue::from_f64(now_ts as f64)],
            )
            .await?;
        if changed == 0 {
            return Ok(None);
        }
        Ok(self.get_document(id).await?.map(|d| d.document))
    }

    pub async fn publish_document(&self, id: &str, visibility: &str) -> Result<Option<(Document, Option<String>)>> {
        let Some(existing) = self.get_document(id).await? else { return Ok(None) };
        let revision_id = existing.document.current_revision_id.clone();
        let source_language = existing.document.source_language.clone();
        let now_ts = now();
        let changed = self.run(
            "UPDATE documents SET status = 'published', visibility = ?5, published_revision_id = ?2, published_title = title, published_at = COALESCE(published_at, ?3), source_language = ?4, published_source_language = ?4, updated_at = ?3 WHERE id = ?1 AND current_revision_id = ?2",
            vec![jstr(id), jstr(&revision_id), JsValue::from_f64(now_ts as f64), jstr(&source_language), jstr(visibility)],
        ).await?;
        if changed == 0 { return Ok(None); }
        self.run("DELETE FROM document_translations WHERE document_id = ?1 AND source_revision_id != ?2", vec![jstr(id), jstr(&revision_id)]).await?;
        self.run("DELETE FROM document_metadata WHERE document_id = ?1 AND source_revision_id != ?2", vec![jstr(id), jstr(&revision_id)]).await?;
        let started_request = if self.user_ai_config(&existing.document.owner_id).await?.is_some() {
            self.start_ai_request(id, &revision_id, "metadata", "").await?
        } else {
            None
        };
        Ok(self.get_document(id).await?.map(|d| (d.document, started_request)))
    }

    pub async fn delete_document(&self, id: &str) -> Result<bool> {
        Ok(self.run("DELETE FROM documents WHERE id = ?1", vec![jstr(id)]).await? == 1)
    }

    pub async fn move_document(&self, input: &DocumentMove<'_>) -> Result<MoveDocumentOutcome> {
        #[derive(Deserialize)]
        struct O { owner_id: String, document_kind: String }
        let moving: Option<O> = self.first("SELECT owner_id, document_kind FROM documents WHERE id = ?1", vec![jstr(input.id)]).await?;
        let Some(moving) = moving else { return Ok(MoveDocumentOutcome::Missing) };
        if moving.document_kind != "article" { return Ok(MoveDocumentOutcome::InvalidTarget) }
        if let Some(parent_id) = input.parent_id {
            let parent: Option<O> = self.first("SELECT owner_id, document_kind FROM documents WHERE id = ?1", vec![jstr(parent_id)]).await?;
            let Some(parent) = parent else { return Ok(MoveDocumentOutcome::InvalidTarget) };
            if parent.owner_id != moving.owner_id || parent.document_kind != "article" || self.is_descendant(input.id, parent_id).await? {
                return Ok(MoveDocumentOutcome::InvalidTarget);
            }
        }
        let Some(sort_key) = self.sibling_sort_key(&moving.owner_id, input.parent_id, input.after_id, input.id).await? else {
            return Ok(MoveDocumentOutcome::InvalidTarget);
        };
        self.run(
            "UPDATE documents SET parent_id = ?2, sort_key = ?3 WHERE id = ?1",
            vec![jstr(input.id), input.parent_id.map_or(JsValue::NULL, jstr), jstr(&sort_key)],
        ).await?;
        match self.get_document(input.id).await? {
            Some(document) => Ok(MoveDocumentOutcome::Moved(Box::new(document))),
            None => Ok(MoveDocumentOutcome::Missing),
        }
    }

    async fn sibling_sort_key(&self, owner_id: &str, parent_id: Option<&str>, after_id: Option<&str>, moving_id: &str) -> Result<Option<String>> {
        #[derive(Deserialize)]
        struct C { id: String, sort_key: String }
        let children: Vec<C> = self
            .all("SELECT id, sort_key FROM documents WHERE owner_id = ?1 AND parent_id IS ?2 ORDER BY sort_key, id", vec![jstr(owner_id), parent_id.map_or(JsValue::NULL, jstr)])
            .await?;
        let after_position = match after_id {
            None => None,
            Some(after) if after != moving_id => match children.iter().position(|c| c.id == after) {
                Some(position) => Some(position),
                None => return Ok(None),
            },
            Some(_) => return Ok(None),
        };
        let (lower, start) = match after_position {
            Some(position) => (frac(&children[position].sort_key), position + 1),
            None => (None, 0),
        };
        let upper = children[start..].iter().find(|c| c.id != moving_id).and_then(|c| frac(&c.sort_key));
        let index = match (lower, upper) {
            (Some(lower), Some(upper)) => fractional_index::FractionalIndex::new_between(&lower, &upper),
            (Some(lower), None) => Some(fractional_index::FractionalIndex::new_after(&lower)),
            (None, Some(upper)) => Some(fractional_index::FractionalIndex::new_before(&upper)),
            (None, None) => Some(fractional_index::FractionalIndex::default()),
        };
        Ok(index.map(|index| index.to_string()))
    }

    pub async fn document_readers(&self, document_id: &str) -> Result<Vec<DocumentReader>> {
        self.all(
            "SELECT user_id, created_at FROM document_readers WHERE document_id = ?1 ORDER BY created_at, user_id",
            vec![jstr(document_id)],
        ).await
    }

    pub async fn grant_document_reader(&self, document_id: &str, user_id: &str) -> Result<bool> {
        let changed = self.run(
            "INSERT INTO document_readers(document_id, user_id, created_at) VALUES (?1, ?2, ?3) ON CONFLICT(document_id, user_id) DO NOTHING",
            vec![jstr(document_id), jstr(user_id), JsValue::from_f64(now() as f64)],
        ).await?;
        Ok(changed == 1)
    }

    pub async fn revoke_document_reader(&self, document_id: &str, user_id: &str) -> Result<bool> {
        let changed = self.run(
            "DELETE FROM document_readers WHERE document_id = ?1 AND user_id = ?2",
            vec![jstr(document_id), jstr(user_id)],
        ).await?;
        Ok(changed == 1)
    }

    pub async fn create_public_comment(&self, input: &NewDocumentComment<'_>) -> Result<Option<DocumentComment>> {
        #[derive(Deserialize)]
        struct P { published_revision_id: String, published_source_language: String }
        let publication: Option<P> = self.first(
            "SELECT published_revision_id, published_source_language FROM documents WHERE id = ?1 AND document_kind = 'article' AND status = 'published' AND visibility = 'public' AND published_revision_id IS NOT NULL AND published_source_language IS NOT NULL",
            vec![jstr(input.document_id)],
        ).await?;
        let Some(publication) = publication else { return Ok(None) };
        if input.language != publication.published_source_language {
            #[derive(Deserialize)]
            struct One { #[allow(dead_code)] one: i64 }
            let exists: Option<One> = self.first(
                "SELECT 1 AS one FROM document_translations WHERE document_id = ?1 AND source_revision_id = ?2 AND language = ?3",
                vec![jstr(input.document_id), jstr(&publication.published_revision_id), jstr(input.language)],
            ).await?;
            if exists.is_none() { return Ok(None) }
        }
        let comment = DocumentComment {
            id: uuid::Uuid::new_v4().to_string(),
            document_id: input.document_id.to_owned(),
            author_id: input.author_id.to_owned(),
            language: input.language.to_owned(),
            content: input.content.to_owned(),
            quote: input.quote.map(str::to_owned),
            prefix: input.prefix.map(str::to_owned),
            suffix: input.suffix.map(str::to_owned),
            created_at: now(),
        };
        self.run(
            "INSERT INTO document_comments(id, document_id, source_revision_id, author_id, language, content, quote, prefix, suffix, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            vec![jstr(&comment.id), jstr(&comment.document_id), jstr(&publication.published_revision_id), jstr(&comment.author_id), jstr(&comment.language), jstr(&comment.content), comment.quote.as_deref().map_or(JsValue::NULL, jstr), comment.prefix.as_deref().map_or(JsValue::NULL, jstr), comment.suffix.as_deref().map_or(JsValue::NULL, jstr), JsValue::from_f64(comment.created_at as f64)],
        ).await?;
        Ok(Some(comment))
    }

    pub async fn publication_time(&self, id: &str) -> Result<Option<Option<i64>>> {
        #[derive(Deserialize)]
        struct P { published_at: Option<i64> }
        let row: Option<P> = self.first("SELECT published_at FROM documents WHERE id = ?1", vec![jstr(id)]).await?;
        Ok(row.map(|r| r.published_at))
    }

    pub async fn update_publication_time(&self, id: &str, published_at: i64) -> Result<Option<i64>> {
        let changed = self.run(
            "UPDATE documents SET published_at = ?2 WHERE id = ?1",
            vec![jstr(id), JsValue::from_f64(published_at as f64)],
        ).await?;
        Ok((changed == 1).then_some(published_at))
    }
}

pub fn visibility_of(status: &str) -> String {
    if status == "published" { "public".to_owned() } else { "private".to_owned() }
}


impl Db {
    pub async fn sitemap_data(&self) -> Result<crate::seo::SitemapData> {
        use std::collections::HashMap;
        #[derive(Deserialize)]
        struct DocRow {
            id: String,
            owner_id: String,
            published_at: i64,
            source_language: String,
            source_revision_id: String,
        }
        let docs: Vec<DocRow> = self
            .all(
                "SELECT id, owner_id, published_at, published_source_language AS source_language, published_revision_id AS source_revision_id FROM documents WHERE document_kind = 'article' AND status = 'published' AND visibility = 'public' AND published_title IS NOT NULL AND published_at IS NOT NULL AND published_source_language IS NOT NULL AND published_revision_id IS NOT NULL ORDER BY published_at DESC, id DESC",
                vec![],
            )
            .await?;

        let mut langs_by_doc: HashMap<String, Vec<String>> = HashMap::new();
        let revisions: Vec<String> = docs.iter().map(|d| d.source_revision_id.clone()).collect();
        for chunk in revisions.chunks(50) {
            let placeholders = (1..=chunk.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(",");
            let params: Vec<JsValue> = chunk.iter().map(|r| jstr(r)).collect();
            #[derive(Deserialize)]
            struct T {
                document_id: String,
                language: String,
            }
            let rows: Vec<T> = self
                .all(
                    &format!("SELECT document_id, language FROM document_translations WHERE source_revision_id IN ({placeholders}) ORDER BY language"),
                    params,
                )
                .await?;
            for r in rows {
                langs_by_doc.entry(r.document_id).or_default().push(r.language);
            }
        }

        let mut author_latest: HashMap<String, i64> = HashMap::new();
        for d in &docs {
            author_latest
                .entry(d.owner_id.clone())
                .and_modify(|ts| *ts = (*ts).max(d.published_at))
                .or_insert(d.published_at);
        }

        let documents = docs
            .into_iter()
            .map(|d| {
                let extra = langs_by_doc.remove(&d.id).unwrap_or_default();
                let available_languages = crate::seo::dedup_languages(&d.source_language, &extra);
                crate::seo::SitemapDocument {
                    id: d.id,
                    published_at: d.published_at,
                    source_language: d.source_language,
                    available_languages,
                }
            })
            .collect();

        #[derive(Deserialize)]
        struct ProfileRow {
            id: String,
            owner_id: String,
            published_at: i64,
            source_language: String,
            source_revision_id: String,
        }
        let profiles: Vec<ProfileRow> = self
            .all(
                "SELECT id, owner_id, published_at, published_source_language AS source_language, published_revision_id AS source_revision_id FROM documents WHERE document_kind = 'profile' AND status = 'published' AND visibility = 'public' AND published_title IS NOT NULL AND published_at IS NOT NULL AND published_source_language IS NOT NULL AND published_revision_id IS NOT NULL",
                vec![],
            )
            .await?;

        let mut profile_langs: HashMap<String, Vec<String>> = HashMap::new();
        let prof_revs: Vec<String> = profiles.iter().map(|p| p.source_revision_id.clone()).collect();
        for chunk in prof_revs.chunks(50) {
            let placeholders = (1..=chunk.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(",");
            let params: Vec<JsValue> = chunk.iter().map(|r| jstr(r)).collect();
            #[derive(Deserialize)]
            struct T {
                document_id: String,
                language: String,
            }
            let rows: Vec<T> = self
                .all(
                    &format!("SELECT document_id, language FROM document_translations WHERE source_revision_id IN ({placeholders}) ORDER BY language"),
                    params,
                )
                .await?;
            for r in rows {
                profile_langs.entry(r.document_id).or_default().push(r.language);
            }
        }

        let mut authors_map: HashMap<String, crate::seo::SitemapAuthor> = HashMap::new();
        for p in profiles {
            let extra = profile_langs.remove(&p.id).unwrap_or_default();
            let available_languages = crate::seo::dedup_languages(&p.source_language, &extra);
            let latest = author_latest
                .get(&p.owner_id)
                .copied()
                .unwrap_or(0)
                .max(p.published_at);
            authors_map.insert(
                p.owner_id.clone(),
                crate::seo::SitemapAuthor {
                    owner_id: p.owner_id,
                    last_modified: latest,
                    source_language: Some(p.source_language),
                    available_languages,
                },
            );
        }
        for (owner_id, latest) in author_latest {
            authors_map
                .entry(owner_id.clone())
                .or_insert_with(|| crate::seo::SitemapAuthor {
                    owner_id,
                    last_modified: latest,
                    source_language: None,
                    available_languages: Vec::new(),
                });
        }
        let mut authors: Vec<crate::seo::SitemapAuthor> = authors_map.into_values().collect();
        authors.sort_by(|a, b| b.last_modified.cmp(&a.last_modified).then_with(|| a.owner_id.cmp(&b.owner_id)));

        Ok(crate::seo::SitemapData { documents, authors })
    }

    pub async fn public_document_index(
        &self,
        language: Option<&str>,
    ) -> Result<Vec<crate::seo::PublicDocumentIndexEntry>> {
        use std::collections::HashMap;
        #[derive(Deserialize)]
        struct Row {
            id: String,
            owner_id: String,
            title: String,
            source_language: String,
            source_revision_id: String,
            published_at: i64,
        }
        let publications: Vec<Row> = self
            .all(
                "SELECT d.id, d.owner_id, d.published_title AS title, d.published_source_language AS source_language, d.published_revision_id AS source_revision_id, d.published_at FROM documents d WHERE d.document_kind = 'article' AND d.status = 'published' AND d.visibility = 'public' AND d.published_title IS NOT NULL AND d.published_at IS NOT NULL AND d.published_source_language IS NOT NULL AND d.published_revision_id IS NOT NULL ORDER BY d.published_at DESC, d.id DESC",
                vec![],
            )
            .await?;
        if publications.is_empty() {
            return Ok(Vec::new());
        }

        let revisions: Vec<String> = publications.iter().map(|p| p.source_revision_id.clone()).collect();
        let mut translated_titles: HashMap<(String, String), String> = HashMap::new();
        let mut langs_by_doc: HashMap<String, Vec<String>> = HashMap::new();
        let mut metadata_rows: HashMap<(String, String), String> = HashMap::new();

        for chunk in revisions.chunks(50) {
            let placeholders = (1..=chunk.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(",");
            let params = || chunk.iter().map(|r| jstr(r)).collect::<Vec<JsValue>>();

            #[derive(Deserialize)]
            struct T {
                document_id: String,
                language: String,
                title: String,
            }
            let rows: Vec<T> = self
                .all(
                    &format!("SELECT document_id, language, title FROM document_translations WHERE source_revision_id IN ({placeholders}) ORDER BY language"),
                    params(),
                )
                .await?;
            for row in rows {
                langs_by_doc.entry(row.document_id.clone()).or_default().push(row.language.clone());
                translated_titles.insert((row.document_id, row.language), row.title);
            }

            #[derive(Deserialize)]
            struct M {
                document_id: String,
                language: String,
                metadata_json: String,
            }
            let rows: Vec<M> = self
                .all(
                    &format!("SELECT document_id, language, metadata_json FROM document_metadata WHERE source_revision_id IN ({placeholders})"),
                    params(),
                )
                .await?;
            for row in rows {
                metadata_rows.insert((row.document_id, row.language), row.metadata_json);
            }
        }

        let mut entries = Vec::with_capacity(publications.len());
        for p in publications {
            let target = language.filter(|l| !l.eq_ignore_ascii_case(&p.source_language));
            let translated_title =
                target.and_then(|l| translated_titles.get(&(p.id.clone(), l.to_owned())).cloned());
            let (title, resolved_lang) = match translated_title {
                Some(t) => (t, target.unwrap_or(&p.source_language).to_owned()),
                None => (p.title.clone(), p.source_language.clone()),
            };
            let (metadata, is_metadata_fallback) = match metadata_rows.get(&(p.id.clone(), resolved_lang.clone())) {
                Some(json) => (metadata_from_json(json), false),
                None => {
                    let source = metadata_rows.get(&(p.id.clone(), p.source_language.clone()));
                    (
                        source.map(|json| metadata_from_json(json)).unwrap_or_default(),
                        resolved_lang != p.source_language,
                    )
                }
            };
            let extra = langs_by_doc.remove(&p.id).unwrap_or_default();
            let available_languages = crate::seo::dedup_languages(&p.source_language, &extra);
            entries.push(crate::seo::PublicDocumentIndexEntry {
                summary: PublicDocumentSummary {
                    id: p.id,
                    owner_id: p.owner_id,
                    title,
                    metadata,
                    language: resolved_lang,
                    is_metadata_fallback,
                    metadata_status: None,
                    published_at: p.published_at,
                },
                source_language: p.source_language,
                available_languages,
            });
        }
        Ok(entries)
    }

    pub async fn public_documents_full(
        &self,
        language: Option<&str>,
        limit: Option<usize>,
    ) -> Result<Vec<crate::seo::PublicDocumentFull>> {
        use std::collections::HashMap;
        let sql = match limit {
            Some(n) => format!(
                "SELECT d.id, d.owner_id, d.published_title AS title, r.content, d.published_source_language AS source_language, d.visibility, d.published_revision_id AS source_revision_id, d.published_at FROM documents d JOIN document_revisions r ON r.id = d.published_revision_id AND r.document_id = d.id WHERE d.document_kind = 'article' AND d.status = 'published' AND d.visibility = 'public' AND d.published_title IS NOT NULL AND d.published_at IS NOT NULL AND d.published_source_language IS NOT NULL ORDER BY d.published_at DESC, d.id DESC LIMIT {n}"
            ),
            None => "SELECT d.id, d.owner_id, d.published_title AS title, r.content, d.published_source_language AS source_language, d.visibility, d.published_revision_id AS source_revision_id, d.published_at FROM documents d JOIN document_revisions r ON r.id = d.published_revision_id AND r.document_id = d.id WHERE d.document_kind = 'article' AND d.status = 'published' AND d.visibility = 'public' AND d.published_title IS NOT NULL AND d.published_at IS NOT NULL AND d.published_source_language IS NOT NULL ORDER BY d.published_at DESC, d.id DESC".to_owned(),
        };
        let publications: Vec<PublicationRow> = self.all(&sql, vec![]).await?;
        if publications.is_empty() {
            return Ok(Vec::new());
        }

        let revisions: Vec<String> = publications.iter().map(|p| p.source_revision_id.clone()).collect();
        let mut langs_by_doc: HashMap<String, Vec<String>> = HashMap::new();
        let mut translated_docs: HashMap<(String, String), (String, String)> = HashMap::new();
        let mut metadata_rows: HashMap<(String, String), String> = HashMap::new();

        for chunk in revisions.chunks(50) {
            let placeholders = (1..=chunk.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(",");
            let params = || chunk.iter().map(|r| jstr(r)).collect::<Vec<JsValue>>();

            if let Some(target_lang) = language {
                #[derive(Deserialize)]
                struct T {
                    document_id: String,
                    language: String,
                    title: String,
                    content: String,
                }
                let mut bind_params = params();
                bind_params.push(jstr(target_lang));
                let lang_placeholder = format!("?{}", chunk.len() + 1);
                let rows: Vec<T> = self
                    .all(
                        &format!("SELECT document_id, language, title, content FROM document_translations WHERE source_revision_id IN ({placeholders}) AND language = {lang_placeholder}"),
                        bind_params,
                    )
                    .await?;
                for row in rows {
                    translated_docs.insert((row.document_id, row.language), (row.title, row.content));
                }
            }

            #[derive(Deserialize)]
            struct L {
                document_id: String,
                language: String,
            }
            let rows: Vec<L> = self
                .all(
                    &format!("SELECT document_id, language FROM document_translations WHERE source_revision_id IN ({placeholders}) ORDER BY language"),
                    params(),
                )
                .await?;
            for row in rows {
                langs_by_doc.entry(row.document_id).or_default().push(row.language);
            }

            #[derive(Deserialize)]
            struct M {
                document_id: String,
                language: String,
                metadata_json: String,
            }
            let rows: Vec<M> = self
                .all(
                    &format!("SELECT document_id, language, metadata_json FROM document_metadata WHERE source_revision_id IN ({placeholders})"),
                    params(),
                )
                .await?;
            for row in rows {
                metadata_rows.insert((row.document_id, row.language), row.metadata_json);
            }
        }

        let mut out = Vec::with_capacity(publications.len());
        for p in publications {
            let target = language.filter(|l| !l.eq_ignore_ascii_case(&p.source_language));
            let (title, content, resolved_lang) = match target.and_then(|l| translated_docs.remove(&(p.id.clone(), l.to_owned()))) {
                Some((t, c)) => (t, c, target.unwrap_or(&p.source_language).to_owned()),
                None => (p.title, p.content, p.source_language.clone()),
            };
            let metadata = metadata_rows
                .get(&(p.id.clone(), resolved_lang.clone()))
                .or_else(|| metadata_rows.get(&(p.id.clone(), p.source_language.clone())))
                .map(|j| metadata_from_json(j))
                .unwrap_or_default();
            let extra = langs_by_doc.remove(&p.id).unwrap_or_default();
            let available_languages = crate::seo::dedup_languages(&p.source_language, &extra);
            out.push(crate::seo::PublicDocumentFull {
                id: p.id,
                owner_id: p.owner_id,
                title,
                content,
                source_language: p.source_language,
                language: resolved_lang,
                available_languages,
                metadata,
                published_at: p.published_at,
            });
        }
        Ok(out)
    }

    pub async fn public_author_summaries(&self) -> Result<Vec<crate::seo::PublicAuthorSummary>> {
        use std::collections::HashMap;
        #[derive(Deserialize)]
        struct CountRow {
            owner_id: String,
            cnt: i64,
            latest: i64,
        }
        let counts: Vec<CountRow> = self
            .all(
                "SELECT owner_id, COUNT(*) AS cnt, MAX(published_at) AS latest FROM documents WHERE document_kind = 'article' AND status = 'published' AND visibility = 'public' AND published_at IS NOT NULL GROUP BY owner_id",
                vec![],
            )
            .await?;

        let profiles: Vec<PublicationRow> = self
            .all(
                "SELECT d.id, d.owner_id, d.published_title AS title, r.content, d.published_source_language AS source_language, d.visibility, d.published_revision_id AS source_revision_id, d.published_at FROM documents d JOIN document_revisions r ON r.id = d.published_revision_id AND r.document_id = d.id WHERE d.document_kind = 'profile' AND d.status = 'published' AND d.visibility = 'public' AND d.published_title IS NOT NULL AND d.published_at IS NOT NULL AND d.published_source_language IS NOT NULL",
                vec![],
            )
            .await?;

        let mut map: HashMap<String, crate::seo::PublicAuthorSummary> = HashMap::new();
        for c in counts {
            let display_name = crate::seo::extract_author_display_name(None, None, &c.owner_id);
            map.insert(
                c.owner_id.clone(),
                crate::seo::PublicAuthorSummary {
                    owner_id: c.owner_id,
                    display_name,
                    description: String::new(),
                    profile_content: None,
                    article_count: usize::try_from(c.cnt).unwrap_or(0),
                    latest_published_at: c.latest,
                    available_languages: Vec::new(),
                },
            );
        }

        for p in profiles {
            let (meta, _) = self.published_metadata(&p, &p.source_language).await?;
            let extra = self.translation_languages(&p.id, &p.source_revision_id).await?;
            let langs = crate::seo::dedup_languages(&p.source_language, &extra);
            let display_name =
                crate::seo::extract_author_display_name(Some(&p.title), Some(&p.content), &p.owner_id);
            let description = crate::seo::best_description(&meta, &p.content, "");
            map.entry(p.owner_id.clone())
                .and_modify(|entry| {
                    entry.display_name = display_name.clone();
                    entry.description = description.clone();
                    entry.profile_content = Some(p.content.clone());
                    entry.latest_published_at = entry.latest_published_at.max(p.published_at);
                    entry.available_languages = langs.clone();
                })
                .or_insert_with(|| crate::seo::PublicAuthorSummary {
                    owner_id: p.owner_id,
                    display_name,
                    description,
                    profile_content: Some(p.content),
                    article_count: 0,
                    latest_published_at: p.published_at,
                    available_languages: langs,
                });
        }

        let mut list: Vec<crate::seo::PublicAuthorSummary> = map.into_values().collect();
        list.sort_by(|a, b| {
            b.article_count
                .cmp(&a.article_count)
                .then_with(|| b.latest_published_at.cmp(&a.latest_published_at))
        });
        Ok(list)
    }

    pub async fn public_documents_by_owner(
        &self,
        owner_id: &str,
        language: Option<&str>,
    ) -> Result<Vec<PublicDocumentSummary>> {
        let all = self.public_documents(language).await?;
        Ok(all.into_iter().filter(|d| d.owner_id == owner_id).collect())
    }

    pub async fn author_display_name(&self, owner_id: &str) -> Result<String> {
        #[derive(Deserialize)]
        struct P {
            title: String,
            content: String,
        }
        let row: Option<P> = self
            .first(
                "SELECT d.published_title AS title, r.content FROM documents d JOIN document_revisions r ON r.id = d.published_revision_id AND r.document_id = d.id WHERE d.owner_id = ?1 AND d.document_kind = 'profile' AND d.status = 'published' AND d.visibility = 'public' AND d.published_title IS NOT NULL LIMIT 1",
                vec![jstr(owner_id)],
            )
            .await?;
        Ok(match row {
            Some(p) => crate::seo::extract_author_display_name(Some(&p.title), Some(&p.content), owner_id),
            None => crate::seo::extract_author_display_name(None, None, owner_id),
        })
    }
}
