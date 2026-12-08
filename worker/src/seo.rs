//! SEO & GEO generation: robots.txt, sitemap.xml, llms.txt, llms-full.txt,
//! RSS 2.0 feed, Markdown content negotiation, JSON-LD, Open Graph / Twitter
//! metadata, hreflang clusters, and safe semantic HTML SSR injection.

use chrono::{DateTime, Utc};
use serde_json::{json, Value};

use crate::models::{
    PublicDocumentDetail, PublicDocumentSummary, PublicUserProfile, PublishedMetadata,
};

pub const DEFAULT_SITE_ORIGIN: &str = "https://docs.ntnl.io";
pub const SITE_NAME: &str = "Docs";
pub const PUBLISHER_NAME: &str = "No Trade No Life (NTNL)";
pub const PUBLISHER_URL: &str = "https://www.ntnl.io";
pub const DEFAULT_DESCRIPTION_ZH: &str = "Docs 是 No Trade No Life (NTNL) 推出的 AI 原生 Markdown 出版与公开知识库，涵盖量化交易、金融科技、AI Agent、上下文工程与软件系统实践。";
pub const DEFAULT_DESCRIPTION_EN: &str = "Docs is an AI-native Markdown publishing platform and public knowledge base by No Trade No Life (NTNL), covering quantitative trading, FinTech, AI agents, context engineering, and software systems.";

#[derive(Clone, Debug)]
pub struct SiteContext {
    pub canonical_origin: String,
    pub is_canonical_host: bool,
}

impl SiteContext {
    pub fn from_request(canonical_origin: &str, request_host: &str) -> Self {
        let origin = canonical_origin.trim_end_matches('/').to_owned();
        let canonical_host = origin
            .strip_prefix("https://")
            .or_else(|| origin.strip_prefix("http://"))
            .unwrap_or(&origin)
            .split('/')
            .next()
            .unwrap_or("")
            .split(':')
            .next()
            .unwrap_or("");
        let req_host = request_host.split(':').next().unwrap_or("");
        let is_canonical_host = !canonical_host.is_empty()
            && req_host.eq_ignore_ascii_case(canonical_host);
        Self {
            canonical_origin: origin,
            is_canonical_host,
        }
    }

    pub fn url(&self, path: &str) -> String {
        if path.starts_with('/') {
            format!("{}{path}", self.canonical_origin)
        } else {
            format!("{}/{path}", self.canonical_origin)
        }
    }

    pub fn default_og_image(&self) -> String {
        self.url("/og-default.png")
    }

    pub fn robots_directive(&self, indexable: bool) -> &'static str {
        if !indexable {
            "noindex, nofollow"
        } else if self.is_canonical_host {
            "index, follow, max-snippet:-1, max-image-preview:large, max-video-preview:-1"
        } else {
            "noindex, follow"
        }
    }

    pub fn x_robots_tag(&self, indexable: bool) -> Option<&'static str> {
        if !indexable {
            Some("noindex, nofollow")
        } else if !self.is_canonical_host {
            Some("noindex, follow")
        } else {
            None
        }
    }
}

#[derive(Clone, Debug)]
pub struct SitemapDocument {
    pub id: String,
    pub published_at: i64,
    pub source_language: String,
    pub available_languages: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct SitemapAuthor {
    pub owner_id: String,
    pub last_modified: i64,
    pub source_language: Option<String>,
    pub available_languages: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct SitemapData {
    pub documents: Vec<SitemapDocument>,
    pub authors: Vec<SitemapAuthor>,
}

#[derive(Clone, Debug)]
pub struct PublicDocumentIndexEntry {
    pub summary: PublicDocumentSummary,
    pub source_language: String,
    pub available_languages: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct PublicDocumentFull {
    pub id: String,
    pub owner_id: String,
    pub title: String,
    pub content: String,
    pub source_language: String,
    pub language: String,
    pub available_languages: Vec<String>,
    pub metadata: PublishedMetadata,
    pub published_at: i64,
}

#[derive(Clone, Debug)]
pub struct PublicAuthorSummary {
    pub owner_id: String,
    pub display_name: String,
    pub description: String,
    pub profile_content: Option<String>,
    pub article_count: usize,
    pub latest_published_at: i64,
    pub available_languages: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct AlternateLink {
    pub hreflang: String,
    pub href: String,
}

#[derive(Clone, Debug)]
pub struct RenderedPage {
    pub status: u16,
    pub lang: String,
    pub title: String,
    pub description: String,
    pub keywords: Vec<String>,
    pub canonical_url: String,
    pub indexable: bool,
    pub og_type: String,
    pub og_image: String,
    pub published_time: Option<String>,
    pub article_tags: Vec<String>,
    pub alternates: Vec<AlternateLink>,
    pub markdown_url: Option<String>,
    pub json_ld: Option<Value>,
    pub body_html: String,
}

/// Normalize and deduplicate a list of BCP-47 language codes while keeping
/// `source_language` first. Drops empty/"und" placeholders when concrete codes exist.
pub fn dedup_languages(source: &str, others: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let push_if = |list: &mut Vec<String>, code: &str| {
        let trimmed = code.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("und") {
            return;
        }
        if !list.iter().any(|existing| existing.eq_ignore_ascii_case(trimmed)) {
            list.push(trimmed.to_owned());
        }
    };
    push_if(&mut out, source);
    for lang in others {
        push_if(&mut out, lang);
    }
    if out.is_empty() && !source.trim().is_empty() {
        out.push(source.trim().to_owned());
    }
    out
}

/// Returns true when the HTTP `Accept` header explicitly prefers `text/markdown`
/// over `text/html` (for AI agents, Claude Code, Cloudflare Markdown for Agents, etc.).
pub fn prefers_markdown(accept: Option<&str>) -> bool {
    let Some(header) = accept else { return false };
    let mut md_q: Option<f32> = None;
    let mut html_q: Option<f32> = None;

    for part in header.split(',') {
        let mut segments = part.split(';');
        let media_type = segments.next().unwrap_or("").trim().to_ascii_lowercase();
        let mut q = 1.0_f32;
        for param in segments {
            let param = param.trim();
            if let Some(val) = param.strip_prefix("q=").or_else(|| param.strip_prefix("Q=")) {
                if let Ok(parsed) = val.trim().parse::<f32>() {
                    q = parsed.clamp(0.0, 1.0);
                }
            }
        }
        if media_type == "text/markdown" || media_type == "text/x-markdown" {
            md_q = Some(md_q.map_or(q, |cur| cur.max(q)));
        } else if media_type == "text/html" || media_type == "application/xhtml+xml" {
            html_q = Some(html_q.map_or(q, |cur| cur.max(q)));
        }
    }

    match (md_q, html_q) {
        (Some(mq), Some(hq)) => mq > 0.0 && mq >= hq,
        (Some(mq), None) => mq > 0.0,
        _ => false,
    }
}

pub fn format_rfc3339(ts: i64) -> String {
    DateTime::<Utc>::from_timestamp(ts, 0)
        .map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .unwrap_or_else(|| "1970-01-01T00:00:00Z".to_owned())
}

pub fn format_date(ts: i64) -> String {
    DateTime::<Utc>::from_timestamp(ts, 0)
        .map(|dt| dt.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| "1970-01-01".to_owned())
}

pub fn format_rfc2822(ts: i64) -> String {
    DateTime::<Utc>::from_timestamp(ts, 0)
        .map(|dt| dt.to_rfc2822())
        .unwrap_or_else(|| "Thu, 01 Jan 1970 00:00:00 +0000".to_owned())
}

pub fn html_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn cdata_escape(input: &str) -> String {
    input.replace("]]>", "]]]]><![CDATA[>")
}

fn json_ld_escape(value: &Value) -> String {
    let raw = serde_json::to_string(value).unwrap_or_else(|_| "{}".to_owned());
    raw.replace("</", "<\\/")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

fn yaml_quote(input: &str) -> String {
    let escaped = input
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', " ")
        .replace('\r', "");
    format!("\"{escaped}\"")
}

fn truncate_chars(input: &str, max_chars: usize) -> String {
    let normalized: String = input.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = normalized.chars();
    let taken: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{}…", taken.trim_end())
    } else {
        taken
    }
}

/// Strip basic Markdown punctuation to obtain plain text for meta description fallbacks.
pub fn markdown_to_plain_text(markdown: &str) -> String {
    let mut out = String::new();
    let mut in_code_fence = false;
    for line in markdown.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_code_fence = !in_code_fence;
            continue;
        }
        if in_code_fence || trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("![") && trimmed.ends_with(')') {
            continue;
        }
        let cleaned = trimmed
            .trim_start_matches('#')
            .trim_start_matches('>')
            .trim_start_matches("- ")
            .trim_start_matches("* ")
            .trim();
        let cleaned = strip_inline_markdown(cleaned);
        if !cleaned.is_empty() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&cleaned);
            if out.chars().count() >= 220 {
                break;
            }
        }
    }
    truncate_chars(&out, 160)
}

fn strip_inline_markdown(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '!' && i + 1 < chars.len() && chars[i + 1] == '[' {
            if let Some((alt, next_i)) = parse_bracket_paren(&chars, i + 1) {
                out.push_str(&alt);
                i = next_i;
                continue;
            }
        }
        if chars[i] == '[' {
            if let Some((label, next_i)) = parse_bracket_paren(&chars, i) {
                out.push_str(&label);
                i = next_i;
                continue;
            }
        }
        if matches!(chars[i], '`' | '*' | '~') {
            i += 1;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn parse_bracket_paren(chars: &[char], open_bracket: usize) -> Option<(String, usize)> {
    let mut j = open_bracket + 1;
    while j < chars.len() && chars[j] != ']' {
        j += 1;
    }
    if j + 1 >= chars.len() || chars[j + 1] != '(' {
        return None;
    }
    let mut k = j + 2;
    let mut depth = 1usize;
    while k < chars.len() && depth > 0 {
        if chars[k] == '(' {
            depth += 1;
        } else if chars[k] == ')' {
            depth -= 1;
        }
        k += 1;
    }
    if depth != 0 {
        return None;
    }
    let label: String = chars[open_bracket + 1..j].iter().collect();
    Some((label, k))
}

/// Normalize legacy `https://ctx.ntnl.io/media/...` URLs to canonical `https://docs.ntnl.io/media/...`
/// for OG images and structured metadata.
pub fn normalize_media_url(url: &str, canonical_origin: &str) -> String {
    let trimmed = url.trim();
    if let Some(rest) = trimmed.strip_prefix("https://ctx.ntnl.io/media/") {
        return format!("{}/media/{rest}", canonical_origin.trim_end_matches('/'));
    }
    if let Some(rest) = trimmed.strip_prefix("http://ctx.ntnl.io/media/") {
        return format!("{}/media/{rest}", canonical_origin.trim_end_matches('/'));
    }
    if trimmed.starts_with("/media/") {
        return format!("{}{trimmed}", canonical_origin.trim_end_matches('/'));
    }
    trimmed.to_owned()
}

pub fn extract_first_image_url(markdown: &str, canonical_origin: &str) -> Option<String> {
    let chars: Vec<char> = markdown.chars().collect();
    let mut i = 0;
    while i + 2 < chars.len() {
        if chars[i] == '!' && chars[i + 1] == '[' {
            let mut j = i + 2;
            while j < chars.len() && chars[j] != ']' {
                j += 1;
            }
            if j + 1 < chars.len() && chars[j + 1] == '(' {
                let mut k = j + 2;
                while k < chars.len() && chars[k] != ')' && !chars[k].is_whitespace() {
                    k += 1;
                }
                let candidate: String = chars[j + 2..k].iter().collect();
                let normalized = normalize_media_url(&candidate, canonical_origin);
                if normalized.starts_with("https://") || normalized.starts_with("http://") {
                    return Some(normalized);
                }
            }
        }
        i += 1;
    }
    None
}

pub fn extract_same_as_links(markdown: Option<&str>) -> Vec<String> {
    let Some(md) = markdown else {
        return Vec::new();
    };
    let mut links = Vec::new();
    let chars: Vec<char> = md.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '[' && (i == 0 || chars[i - 1] != '!') {
            let mut j = i + 1;
            while j < chars.len() && chars[j] != ']' {
                j += 1;
            }
            if j + 1 < chars.len() && chars[j + 1] == '(' {
                let mut k = j + 2;
                while k < chars.len() && chars[k] != ')' && !chars[k].is_whitespace() {
                    k += 1;
                }
                let url: String = chars[j + 2..k].iter().collect();
                if (url.starts_with("https://") || url.starts_with("http://"))
                    && !url.contains("docs.ntnl.io")
                    && !url.contains("ctx.ntnl.io")
                    && !links.contains(&url)
                {
                    links.push(url);
                }
            }
        }
        i += 1;
    }
    links
}

pub fn extract_author_display_name(
    profile_title: Option<&str>,
    profile_content: Option<&str>,
    owner_id: &str,
) -> String {
    if let Some(title) = profile_title {
        let trimmed = title.trim();
        if !trimmed.is_empty()
            && !trimmed.eq_ignore_ascii_case("profile")
            && trimmed != "个人主页"
        {
            return trimmed.to_owned();
        }
    }
    if let Some(content) = profile_content {
        // Extract backticked handle/name(s) from the first line if present (e.g. "你好，这里是 `CZ`，或者 `zccz14`。")
        if let Some(first_line) = content.lines().find(|l| !l.trim().is_empty()) {
            let mut handles = Vec::new();
            let mut rest = first_line;
            while let Some(start) = rest.find('`') {
                let after = &rest[start + 1..];
                if let Some(end) = after.find('`') {
                    let token = after[..end].trim();
                    if !token.is_empty() && token.len() <= 32 {
                        handles.push(token.to_owned());
                    }
                    rest = &after[end + 1..];
                } else {
                    break;
                }
            }
            if handles.len() >= 2 {
                return format!("{} ({})", handles[0], handles[1]);
            }
            if handles.len() == 1 {
                return handles[0].clone();
            }
        }
    }
    let short: String = owner_id.chars().take(8).collect();
    format!("Author {short}")
}

pub fn best_description(meta: &PublishedMetadata, content: &str, fallback: &str) -> String {
    for candidate in [&meta.description, &meta.short_summary, &meta.summary] {
        let trimmed = candidate.trim();
        if !trimmed.is_empty() {
            return truncate_chars(trimmed, 180);
        }
    }
    let plain = markdown_to_plain_text(content);
    if !plain.is_empty() {
        plain
    } else {
        fallback.to_owned()
    }
}

pub fn render_robots_txt(ctx: &SiteContext) -> String {
    if !ctx.is_canonical_host {
        return format!(
            "User-agent: *\nAllow: /media/\nDisallow: /\n\nSitemap: {}\n",
            ctx.url("/sitemap.xml")
        );
    }
    format!(
        "# Docs ({origin}) — AI-native Markdown publishing & public knowledge base\n\
# Machine-readable knowledge index: {origin}/llms.txt\n\
# Full Markdown corpus: {origin}/llms-full.txt\n\
# RSS feed: {origin}/feed.xml\n\
\n\
User-agent: *\n\
Allow: /\n\
Allow: /square\n\
Allow: /p/\n\
Allow: /u/\n\
Allow: /media/\n\
Allow: /llms.txt\n\
Allow: /llms-full.txt\n\
Allow: /feed.xml\n\
Allow: /rss.xml\n\
Allow: /sitemap.xml\n\
Disallow: /api/v1/\n\
Disallow: /documents\n\
Disallow: /admin\n\
Disallow: /settings\n\
\n\
Sitemap: {origin}/sitemap.xml\n",
        origin = ctx.canonical_origin
    )
}

fn lang_query_url(base_url: &str, lang: &str, source_lang: &str) -> String {
    if lang.eq_ignore_ascii_case(source_lang) {
        base_url.to_owned()
    } else {
        format!("{base_url}?lang={lang}")
    }
}

pub fn render_sitemap_xml(ctx: &SiteContext, data: &SitemapData) -> String {
    let mut out = String::with_capacity(16 * 1024);
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\" xmlns:xhtml=\"http://www.w3.org/1999/xhtml\">\n");

    let latest_ts = data
        .documents
        .iter()
        .map(|d| d.published_at)
        .max()
        .unwrap_or(0);

    // Root and /square
    let root_url = ctx.url("/");
    let root_en = ctx.url("/?lang=en-US");
    write_sitemap_url(
        &mut out,
        &root_url,
        (latest_ts > 0).then(|| format_rfc3339(latest_ts)),
        Some("daily"),
        Some("1.0"),
        &[
            ("zh-CN", root_url.as_str()),
            ("en-US", root_en.as_str()),
            ("x-default", root_url.as_str()),
        ],
    );
    write_sitemap_url(
        &mut out,
        &root_en,
        (latest_ts > 0).then(|| format_rfc3339(latest_ts)),
        Some("daily"),
        Some("0.9"),
        &[
            ("zh-CN", root_url.as_str()),
            ("en-US", root_en.as_str()),
            ("x-default", root_url.as_str()),
        ],
    );

    // Public articles + translated language variants
    for doc in &data.documents {
        let base_url = ctx.url(&format!("/p/{}", doc.id));
        let langs = dedup_languages(&doc.source_language, &doc.available_languages);
        let effective_source = langs
            .first()
            .map(String::as_str)
            .unwrap_or(&doc.source_language);
        let mut alternates: Vec<(String, String)> = langs
            .iter()
            .map(|l| (l.clone(), lang_query_url(&base_url, l, effective_source)))
            .collect();
        alternates.push(("x-default".to_owned(), base_url.clone()));
        let alt_refs: Vec<(&str, &str)> = alternates
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let lastmod = Some(format_rfc3339(doc.published_at));

        for (idx, lang) in langs.iter().enumerate() {
            let loc = lang_query_url(&base_url, lang, effective_source);
            let priority = if idx == 0 { "0.8" } else { "0.7" };
            write_sitemap_url(
                &mut out,
                &loc,
                lastmod.clone(),
                Some("weekly"),
                Some(priority),
                &alt_refs,
            );
        }
    }

    // Public author profiles
    for author in &data.authors {
        let base_url = ctx.url(&format!("/u/{}", author.owner_id));
        let lastmod = (author.last_modified > 0).then(|| format_rfc3339(author.last_modified));
        if let Some(src) = author.source_language.as_deref() {
            let langs = dedup_languages(src, &author.available_languages);
            let effective_source = langs.first().map(String::as_str).unwrap_or(src);
            let mut alternates: Vec<(String, String)> = langs
                .iter()
                .map(|l| (l.clone(), lang_query_url(&base_url, l, effective_source)))
                .collect();
            alternates.push(("x-default".to_owned(), base_url.clone()));
            let alt_refs: Vec<(&str, &str)> = alternates
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            write_sitemap_url(
                &mut out,
                &base_url,
                lastmod,
                Some("weekly"),
                Some("0.6"),
                &alt_refs,
            );
        } else {
            write_sitemap_url(&mut out, &base_url, lastmod, Some("weekly"), Some("0.5"), &[]);
        }
    }

    out.push_str("</urlset>\n");
    out
}

fn write_sitemap_url(
    out: &mut String,
    loc: &str,
    lastmod: Option<String>,
    changefreq: Option<&str>,
    priority: Option<&str>,
    alternates: &[(&str, &str)],
) {
    out.push_str("  <url>\n");
    out.push_str(&format!("    <loc>{}</loc>\n", xml_escape(loc)));
    if let Some(lm) = lastmod {
        out.push_str(&format!("    <lastmod>{}</lastmod>\n", xml_escape(&lm)));
    }
    if let Some(cf) = changefreq {
        out.push_str(&format!("    <changefreq>{cf}</changefreq>\n"));
    }
    if let Some(pr) = priority {
        out.push_str(&format!("    <priority>{pr}</priority>\n"));
    }
    for (hreflang, href) in alternates {
        out.push_str(&format!(
            "    <xhtml:link rel=\"alternate\" hreflang=\"{}\" href=\"{}\" />\n",
            xml_escape(hreflang),
            xml_escape(href)
        ));
    }
    out.push_str("  </url>\n");
}

pub fn render_llms_txt(
    ctx: &SiteContext,
    authors: &[PublicAuthorSummary],
    docs: &[PublicDocumentIndexEntry],
) -> String {
    let mut out = String::with_capacity(24 * 1024);
    out.push_str("# Docs (docs.ntnl.io)\n\n");
    out.push_str("> AI-native Markdown publishing platform and public knowledge base by No Trade No Life (NTNL). ");
    out.push_str("Features original articles on quantitative trading, FinTech, AI agents, context engineering, and software architecture, with structured AI summaries and bilingual zh-CN / en-US translations.\n\n");

    out.push_str("## Machine-Readable Endpoints\n\n");
    out.push_str(&format!(
        "- [Full Corpus (Markdown)]({}): All {} public articles in one Markdown document (supports `?lang=en-US` or `?lang=zh-CN`).\n",
        ctx.url("/llms-full.txt"),
        docs.len()
    ));
    out.push_str(&format!(
        "- [RSS 2.0 Feed]({}): Latest public articles with full content (supports `?lang=en-US` or `?lang=zh-CN`).\n",
        ctx.url("/feed.xml")
    ));
    out.push_str(&format!(
        "- [XML Sitemap]({}): Complete canonical URL index with bilingual `hreflang` links.\n",
        ctx.url("/sitemap.xml")
    ));
    out.push_str(&format!(
        "- Single Article Markdown: `{}/p/{{id}}.md` (optional `?lang=en-US`), or send `Accept: text/markdown` to any public URL.\n",
        ctx.canonical_origin
    ));
    out.push_str(&format!(
        "- Public JSON API: `{}/api/public/documents` and `{}/api/public/documents/{{id}}`.\n\n",
        ctx.canonical_origin, ctx.canonical_origin
    ));

    if !authors.is_empty() {
        out.push_str("## Authors\n\n");
        for author in authors {
            let md_url = ctx.url(&format!("/u/{}.md", author.owner_id));
            let html_url = ctx.url(&format!("/u/{}", author.owner_id));
            out.push_str(&format!(
                "- [{}]({}) ([Profile HTML]({})): {} ({} public articles)\n",
                author.display_name,
                md_url,
                html_url,
                if author.description.is_empty() {
                    "Public author on Docs"
                } else {
                    author.description.as_str()
                },
                author.article_count
            ));
        }
        out.push('\n');
    }

    out.push_str(&format!("## Public Articles ({})\n\n", docs.len()));
    for entry in docs {
        let doc = &entry.summary;
        let md_url = ctx.url(&format!("/p/{}.md", doc.id));
        let html_url = ctx.url(&format!("/p/{}", doc.id));
        let desc = best_description(&doc.metadata, "", "");
        let date = format_date(doc.published_at);
        let langs = dedup_languages(&entry.source_language, &entry.available_languages);
        let tags_part = if doc.metadata.tags.is_empty() {
            String::new()
        } else {
            format!(" | Tags: {}", doc.metadata.tags.join(", "))
        };
        let en_part = if langs.iter().any(|l| l.eq_ignore_ascii_case("en-US"))
            && !entry.source_language.eq_ignore_ascii_case("en-US")
        {
            format!(" | [en-US]({}?lang=en-US)", md_url)
        } else {
            String::new()
        };
        if desc.is_empty() {
            out.push_str(&format!(
                "- [{}]({}) ([HTML]({})): Published {} | Languages: {}{}{}\n",
                doc.title,
                md_url,
                html_url,
                date,
                langs.join(", "),
                tags_part,
                en_part
            ));
        } else {
            out.push_str(&format!(
                "- [{}]({}) ([HTML]({})): {} (Published: {} | Languages: {}{}{})\n",
                doc.title,
                md_url,
                html_url,
                desc,
                date,
                langs.join(", "),
                tags_part,
                en_part
            ));
        }
    }

    out
}

pub fn render_llms_full_txt(
    ctx: &SiteContext,
    authors: &[PublicAuthorSummary],
    docs: &[PublicDocumentFull],
    requested_lang: Option<&str>,
) -> String {
    let mut out = String::with_capacity(256 * 1024);
    out.push_str("# Docs (docs.ntnl.io) — Full Public Corpus\n\n");
    out.push_str(&format!(
        "- Site: {}\n- Index: {}\n- Total Public Articles: {}\n",
        ctx.canonical_origin,
        ctx.url("/llms.txt"),
        docs.len()
    ));
    if let Some(lang) = requested_lang {
        out.push_str(&format!("- Requested Language: {lang}\n"));
    }
    out.push('\n');

    if !authors.is_empty() {
        out.push_str("## Authors\n\n");
        for author in authors {
            out.push_str(&format!(
                "### {} ({})\n\n",
                author.display_name,
                ctx.url(&format!("/u/{}", author.owner_id))
            ));
            if let Some(content) = &author.profile_content {
                out.push_str(content.trim());
                out.push_str("\n\n");
            } else if !author.description.is_empty() {
                out.push_str(author.description.trim());
                out.push_str("\n\n");
            }
        }
    }

    out.push_str("## Articles\n\n");
    for doc in docs {
        let base_html = ctx.url(&format!("/p/{}", doc.id));
        let canonical = lang_query_url(&base_html, &doc.language, &doc.source_language);
        let md_url = lang_query_url(
            &ctx.url(&format!("/p/{}.md", doc.id)),
            &doc.language,
            &doc.source_language,
        );
        out.push_str("---\n\n");
        out.push_str(&format!("### {}\n\n", doc.title));
        out.push_str(&format!("- URL: {canonical}\n"));
        out.push_str(&format!("- Markdown: {md_url}\n"));
        out.push_str(&format!("- Author: {}\n", ctx.url(&format!("/u/{}", doc.owner_id))));
        out.push_str(&format!("- Published: {}\n", format_rfc3339(doc.published_at)));
        out.push_str(&format!("- Language: {}\n", doc.language));
        let langs = dedup_languages(&doc.source_language, &doc.available_languages);
        if !langs.is_empty() {
            out.push_str(&format!("- Available Languages: {}\n", langs.join(", ")));
        }
        if !doc.metadata.tags.is_empty() {
            out.push_str(&format!("- Tags: {}\n", doc.metadata.tags.join(", ")));
        }
        if !doc.metadata.description.trim().is_empty() {
            out.push_str(&format!("- Description: {}\n", doc.metadata.description.trim()));
        }
        if !doc.metadata.summary.trim().is_empty() {
            out.push_str(&format!("\n#### Summary\n\n{}\n", doc.metadata.summary.trim()));
        }
        if !doc.metadata.key_points.is_empty() {
            out.push_str("\n#### Key Points\n\n");
            for kp in &doc.metadata.key_points {
                if !kp.trim().is_empty() {
                    out.push_str(&format!("- {}\n", kp.trim()));
                }
            }
        }
        out.push_str("\n#### Content\n\n");
        out.push_str(doc.content.trim());
        out.push_str("\n\n");
    }

    out
}

pub fn render_document_markdown(
    ctx: &SiteContext,
    doc: &PublicDocumentDetail,
    author_name: Option<&str>,
) -> String {
    let base_html = ctx.url(&format!("/p/{}", doc.id));
    let canonical = lang_query_url(&base_html, &doc.language, &doc.source_language);
    let author_url = ctx.url(&format!("/u/{}", doc.owner_id));
    let langs = dedup_languages(&doc.source_language, &doc.available_languages);
    let desc = best_description(&doc.metadata, &doc.content, "");

    let mut out = String::with_capacity(doc.content.len() + 1024);
    out.push_str("---\n");
    out.push_str(&format!("title: {}\n", yaml_quote(&doc.title)));
    out.push_str(&format!("canonical: {}\n", yaml_quote(&canonical)));
    out.push_str(&format!("author_url: {}\n", yaml_quote(&author_url)));
    if let Some(name) = author_name {
        out.push_str(&format!("author: {}\n", yaml_quote(name)));
    }
    out.push_str(&format!(
        "published_at: {}\n",
        yaml_quote(&format_rfc3339(doc.published_at))
    ));
    out.push_str(&format!("language: {}\n", yaml_quote(&doc.language)));
    if !langs.is_empty() {
        let list = langs
            .iter()
            .map(|l| yaml_quote(l))
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!("available_languages: [{list}]\n"));
    }
    if !desc.is_empty() {
        out.push_str(&format!("description: {}\n", yaml_quote(&desc)));
    }
    if !doc.metadata.tags.is_empty() {
        let tags = doc
            .metadata
            .tags
            .iter()
            .map(|t| yaml_quote(t))
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!("tags: [{tags}]\n"));
    }
    if !doc.metadata.audience.trim().is_empty() {
        out.push_str(&format!(
            "audience: {}\n",
            yaml_quote(doc.metadata.audience.trim())
        ));
    }
    out.push_str("---\n\n");
    out.push_str(&format!("# {}\n\n", doc.title));

    if !doc.metadata.summary.trim().is_empty() {
        out.push_str("## Summary\n\n");
        out.push_str(doc.metadata.summary.trim());
        out.push_str("\n\n");
    }
    if !doc.metadata.key_points.is_empty() {
        out.push_str("## Key Points\n\n");
        for kp in &doc.metadata.key_points {
            if !kp.trim().is_empty() {
                out.push_str(&format!("- {}\n", kp.trim()));
            }
        }
        out.push('\n');
    }
    out.push_str(doc.content.trim());
    out.push('\n');
    out
}

pub fn render_author_markdown(
    ctx: &SiteContext,
    profile: &PublicUserProfile,
    docs: &[PublicDocumentSummary],
) -> String {
    let display_name = extract_author_display_name(
        profile.profile.as_ref().map(|p| p.title.as_str()),
        profile.profile.as_ref().map(|p| p.content.as_str()),
        &profile.owner_id,
    );
    let canonical = ctx.url(&format!("/u/{}", profile.owner_id));
    let mut out = String::with_capacity(4096);
    out.push_str("---\n");
    out.push_str(&format!("author: {}\n", yaml_quote(&display_name)));
    out.push_str(&format!("canonical: {}\n", yaml_quote(&canonical)));
    out.push_str(&format!("public_articles: {}\n", docs.len()));
    out.push_str("---\n\n");
    out.push_str(&format!("# {display_name}\n\n"));

    if let Some(p) = &profile.profile {
        if !p.metadata.description.trim().is_empty() {
            out.push_str(&format!("> {}\n\n", p.metadata.description.trim()));
        }
        out.push_str(p.content.trim());
        out.push_str("\n\n");
    }

    if !docs.is_empty() {
        out.push_str(&format!("## Published Articles ({})\n\n", docs.len()));
        for doc in docs {
            let md_url = ctx.url(&format!("/p/{}.md", doc.id));
            let html_url = ctx.url(&format!("/p/{}", doc.id));
            let desc = best_description(&doc.metadata, "", "");
            let date = format_date(doc.published_at);
            if desc.is_empty() {
                out.push_str(&format!(
                    "- [{}]({}) ([HTML]({})) — {}\n",
                    doc.title, md_url, html_url, date
                ));
            } else {
                out.push_str(&format!(
                    "- [{}]({}) ([HTML]({})) — {} ({})\n",
                    doc.title, md_url, html_url, desc, date
                ));
            }
        }
    }
    out
}

pub fn render_rss_xml(
    ctx: &SiteContext,
    docs: &[PublicDocumentFull],
    requested_lang: Option<&str>,
) -> String {
    let feed_url = match requested_lang {
        Some(l) if !l.trim().is_empty() => ctx.url(&format!("/feed.xml?lang={}", l.trim())),
        _ => ctx.url("/feed.xml"),
    };
    let is_en = requested_lang.is_some_and(|l| l.to_ascii_lowercase().starts_with("en"));
    let feed_lang = if is_en { "en-US" } else { "zh-CN" };
    let feed_desc = if is_en {
        DEFAULT_DESCRIPTION_EN
    } else {
        DEFAULT_DESCRIPTION_ZH
    };
    let last_build = docs
        .iter()
        .map(|d| d.published_at)
        .max()
        .map(format_rfc2822)
        .unwrap_or_else(|| format_rfc2822(0));

    let mut out = String::with_capacity(64 * 1024);
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<rss version=\"2.0\" xmlns:atom=\"http://www.w3.org/2005/Atom\" xmlns:content=\"http://purl.org/rss/1.0/modules/content/\">\n");
    out.push_str("  <channel>\n");
    out.push_str(&format!("    <title>{SITE_NAME} — {PUBLISHER_NAME}</title>\n"));
    out.push_str(&format!("    <link>{}</link>\n", xml_escape(&ctx.url("/"))));
    out.push_str(&format!(
        "    <description>{}</description>\n",
        xml_escape(feed_desc)
    ));
    out.push_str(&format!("    <language>{feed_lang}</language>\n"));
    out.push_str(&format!("    <lastBuildDate>{last_build}</lastBuildDate>\n"));
    out.push_str(&format!(
        "    <atom:link href=\"{}\" rel=\"self\" type=\"application/rss+xml\" />\n",
        xml_escape(&feed_url)
    ));

    for doc in docs.iter().take(50) {
        let base_html = ctx.url(&format!("/p/{}", doc.id));
        let link = lang_query_url(&base_html, &doc.language, &doc.source_language);
        let desc = best_description(&doc.metadata, &doc.content, "");
        let rendered_html = render_markdown_to_safe_html(&doc.content);
        out.push_str("    <item>\n");
        out.push_str(&format!("      <title>{}</title>\n", xml_escape(&doc.title)));
        out.push_str(&format!("      <link>{}</link>\n", xml_escape(&link)));
        out.push_str(&format!(
            "      <guid isPermaLink=\"true\">{}</guid>\n",
            xml_escape(&link)
        ));
        out.push_str(&format!(
            "      <pubDate>{}</pubDate>\n",
            format_rfc2822(doc.published_at)
        ));
        if !desc.is_empty() {
            out.push_str(&format!(
                "      <description>{}</description>\n",
                xml_escape(&desc)
            ));
        }
        for tag in &doc.metadata.tags {
            if !tag.trim().is_empty() {
                out.push_str(&format!(
                    "      <category>{}</category>\n",
                    xml_escape(tag.trim())
                ));
            }
        }
        out.push_str(&format!(
            "      <content:encoded><![CDATA[{}]]></content:encoded>\n",
            cdata_escape(&rendered_html)
        ));
        out.push_str("    </item>\n");
    }

    out.push_str("  </channel>\n");
    out.push_str("</rss>\n");
    out
}

pub fn build_home_page(
    ctx: &SiteContext,
    docs: &[PublicDocumentIndexEntry],
    requested_lang: Option<&str>,
) -> RenderedPage {
    let is_en = requested_lang.is_some_and(|l| l.to_ascii_lowercase().starts_with("en"));
    let lang = if is_en { "en-US" } else { "zh-CN" };
    let title = if is_en {
        "Docs — Public Writing & Knowledge Base by NTNL".to_owned()
    } else {
        "Docs — 广场 · No Trade No Life (NTNL)".to_owned()
    };
    let description = if is_en {
        DEFAULT_DESCRIPTION_EN.to_owned()
    } else {
        DEFAULT_DESCRIPTION_ZH.to_owned()
    };
    let canonical_url = if is_en {
        ctx.url("/?lang=en-US")
    } else {
        ctx.url("/")
    };
    let alternates = vec![
        AlternateLink {
            hreflang: "zh-CN".to_owned(),
            href: ctx.url("/"),
        },
        AlternateLink {
            hreflang: "en-US".to_owned(),
            href: ctx.url("/?lang=en-US"),
        },
        AlternateLink {
            hreflang: "x-default".to_owned(),
            href: ctx.url("/"),
        },
    ];

    let items: Vec<Value> = docs
        .iter()
        .take(50)
        .enumerate()
        .map(|(i, entry)| {
            let d = &entry.summary;
            let url = lang_query_url(
                &ctx.url(&format!("/p/{}", d.id)),
                &d.language,
                &entry.source_language,
            );
            json!({
                "@type": "ListItem",
                "position": i + 1,
                "url": url,
                "name": d.title
            })
        })
        .collect();

    let json_ld = json!({
        "@context": "https://schema.org",
        "@graph": [
            {
                "@type": "Organization",
                "@id": format!("{}/#organization", ctx.canonical_origin),
                "name": PUBLISHER_NAME,
                "url": PUBLISHER_URL,
                "logo": ctx.url("/docs-mark.svg")
            },
            {
                "@type": "WebSite",
                "@id": format!("{}/#website", ctx.canonical_origin),
                "url": ctx.url("/"),
                "name": SITE_NAME,
                "description": description,
                "inLanguage": ["zh-CN", "en-US"],
                "publisher": { "@id": format!("{}/#organization", ctx.canonical_origin) }
            },
            {
                "@type": "CollectionPage",
                "@id": format!("{canonical_url}#webpage"),
                "url": canonical_url,
                "name": title,
                "description": description,
                "isPartOf": { "@id": format!("{}/#website", ctx.canonical_origin) },
                "mainEntity": {
                    "@type": "ItemList",
                    "numberOfItems": docs.len(),
                    "itemListElement": items
                }
            }
        ]
    });

    let heading = if is_en { "Square" } else { "广场" };
    let mut body = String::with_capacity(16 * 1024);
    body.push_str("<main style=\"max-width:56rem;margin:0 auto;padding:2rem 1.5rem;font-family:system-ui,-apple-system,sans-serif;line-height:1.7\">");
    body.push_str("<header style=\"margin-bottom:2rem\">");
    body.push_str(&format!("<h1 style=\"font-size:1.875rem;font-weight:600;margin:0\">{heading}</h1>"));
    body.push_str(&format!(
        "<p style=\"margin-top:0.75rem;color:#52525b\">{}</p>",
        html_escape(&description)
    ));
    body.push_str("<nav aria-label=\"Language and Feeds\" style=\"margin-top:0.75rem;font-size:0.875rem;display:flex;gap:1rem;flex-wrap:wrap\">");
    body.push_str(&format!("<a href=\"{}\">中文</a>", html_escape(&ctx.url("/"))));
    body.push_str(&format!("<a href=\"{}\">English</a>", html_escape(&ctx.url("/?lang=en-US"))));
    body.push_str(&format!("<a href=\"{}\">RSS</a>", html_escape(&ctx.url("/feed.xml"))));
    body.push_str(&format!("<a href=\"{}\">llms.txt</a>", html_escape(&ctx.url("/llms.txt"))));
    body.push_str(&format!("<a href=\"{}\">llms-full.txt</a>", html_escape(&ctx.url("/llms-full.txt"))));
    body.push_str("</nav></header>");
    body.push_str("<section aria-label=\"Published Articles\">");
    for entry in docs {
        let d = &entry.summary;
        let href = if is_en && d.language.eq_ignore_ascii_case("en-US") && !entry.source_language.eq_ignore_ascii_case("en-US") {
            format!("/p/{}?lang=en-US", d.id)
        } else {
            format!("/p/{}", d.id)
        };
        let desc = best_description(&d.metadata, "", "");
        let iso = format_rfc3339(d.published_at);
        let date = format_date(d.published_at);
        body.push_str("<article style=\"padding:1.25rem 0;border-top:1px solid #e4e4e7\">");
        body.push_str(&format!(
            "<h2 style=\"font-size:1.125rem;font-weight:600;margin:0\"><a href=\"{}\">{}</a></h2>",
            html_escape(&href),
            html_escape(&d.title)
        ));
        body.push_str(&format!(
            "<p style=\"font-size:0.875rem;color:#71717a;margin:0.25rem 0\"><time datetime=\"{iso}\">{date}</time> · <a href=\"/u/{}\">Author</a></p>",
            html_escape(&d.owner_id)
        ));
        if !desc.is_empty() {
            body.push_str(&format!(
                "<p style=\"margin:0.5rem 0 0;color:#3f3f46\">{}</p>",
                html_escape(&desc)
            ));
        }
        if !d.metadata.tags.is_empty() {
            body.push_str("<p style=\"margin:0.5rem 0 0;font-size:0.75rem;color:#71717a\">");
            for (idx, tag) in d.metadata.tags.iter().enumerate() {
                if idx > 0 {
                    body.push_str(" · ");
                }
                body.push_str(&html_escape(tag));
            }
            body.push_str("</p>");
        }
        body.push_str("</article>");
    }
    body.push_str("</section></main>");

    RenderedPage {
        status: 200,
        lang: lang.to_owned(),
        title,
        description,
        keywords: vec![
            "Docs".to_owned(),
            "NTNL".to_owned(),
            "Markdown".to_owned(),
            "AI Agents".to_owned(),
            "Quantitative Trading".to_owned(),
            "Context Engineering".to_owned(),
        ],
        canonical_url,
        indexable: true,
        og_type: "website".to_owned(),
        og_image: ctx.default_og_image(),
        published_time: None,
        article_tags: Vec::new(),
        alternates,
        markdown_url: Some(ctx.url("/llms.txt")),
        json_ld: Some(json_ld),
        body_html: body,
    }
}

pub fn build_document_page(
    ctx: &SiteContext,
    doc: &PublicDocumentDetail,
    author_name: &str,
) -> RenderedPage {
    let base_url = ctx.url(&format!("/p/{}", doc.id));
    let langs = dedup_languages(&doc.source_language, &doc.available_languages);
    let effective_source = langs
        .first()
        .map(String::as_str)
        .unwrap_or(&doc.source_language);
    let canonical_url = if doc.is_translation_fallback {
        base_url.clone()
    } else {
        lang_query_url(&base_url, &doc.language, effective_source)
    };
    let md_base = ctx.url(&format!("/p/{}.md", doc.id));
    let md_url = if doc.is_translation_fallback {
        md_base
    } else {
        lang_query_url(&md_base, &doc.language, effective_source)
    };

    let mut alternates: Vec<AlternateLink> = langs
        .iter()
        .map(|l| AlternateLink {
            hreflang: l.clone(),
            href: lang_query_url(&base_url, l, effective_source),
        })
        .collect();
    alternates.push(AlternateLink {
        hreflang: "x-default".to_owned(),
        href: base_url.clone(),
    });

    let description = best_description(&doc.metadata, &doc.content, DEFAULT_DESCRIPTION_ZH);
    let published_iso = format_rfc3339(doc.published_at);
    let published_date = format_date(doc.published_at);
    let author_url = ctx.url(&format!("/u/{}", doc.owner_id));
    let lang = if doc.language.trim().is_empty() || doc.language.eq_ignore_ascii_case("und") {
        "zh-CN".to_owned()
    } else {
        doc.language.clone()
    };
    let og_image = ctx.url(&crate::og::article_og_image_path(doc, &lang));

    let mut article_ld = json!({
        "@type": "BlogPosting",
        "@id": format!("{canonical_url}#article"),
        "headline": doc.title,
        "description": description,
        "inLanguage": lang,
        "datePublished": published_iso,
        "dateModified": published_iso,
        "url": canonical_url,
        "mainEntityOfPage": {
            "@type": "WebPage",
            "@id": canonical_url
        },
        "image": [og_image],
        "author": {
            "@type": "Person",
            "name": author_name,
            "url": author_url
        },
        "publisher": {
            "@type": "Organization",
            "name": PUBLISHER_NAME,
            "url": PUBLISHER_URL,
            "logo": {
                "@type": "ImageObject",
                "url": ctx.url("/docs-mark.svg")
            }
        }
    });
    if let Value::Object(ref mut map) = article_ld {
        if !doc.metadata.summary.trim().is_empty() {
            map.insert(
                "abstract".to_owned(),
                Value::String(doc.metadata.summary.trim().to_owned()),
            );
        }
        if !doc.metadata.tags.is_empty() {
            map.insert(
                "keywords".to_owned(),
                Value::String(doc.metadata.tags.join(", ")),
            );
        }
        if !doc.metadata.audience.trim().is_empty() {
            map.insert(
                "audience".to_owned(),
                json!({
                    "@type": "Audience",
                    "audienceType": doc.metadata.audience.trim()
                }),
            );
        }
    }

    let json_ld = json!({
        "@context": "https://schema.org",
        "@graph": [
            article_ld,
            {
                "@type": "BreadcrumbList",
                "itemListElement": [
                    {
                        "@type": "ListItem",
                        "position": 1,
                        "name": SITE_NAME,
                        "item": ctx.url("/")
                    },
                    {
                        "@type": "ListItem",
                        "position": 2,
                        "name": doc.title,
                        "item": canonical_url
                    }
                ]
            }
        ]
    });

    let mut body = String::with_capacity(doc.content.len() * 2 + 2048);
    body.push_str("<main style=\"max-width:48rem;margin:0 auto;padding:2rem 1.5rem;font-family:system-ui,-apple-system,sans-serif;line-height:1.75\">");
    body.push_str("<nav aria-label=\"Breadcrumb\" style=\"font-size:0.875rem;margin-bottom:1.5rem;display:flex;gap:0.75rem;flex-wrap:wrap\">");
    body.push_str("<a href=\"/\">← Square</a>");
    body.push_str(&format!(
        "<a href=\"/u/{}\">{}</a>",
        html_escape(&doc.owner_id),
        html_escape(author_name)
    ));
    body.push_str(&format!(
        "<a href=\"{}\">Markdown (.md)</a>",
        html_escape(&md_url)
    ));
    for l in &langs {
        let href = lang_query_url(&format!("/p/{}", doc.id), l, effective_source);
        body.push_str(&format!(
            "<a href=\"{}\" hreflang=\"{}\">{}</a>",
            html_escape(&href),
            html_escape(l),
            html_escape(l)
        ));
    }
    body.push_str("</nav>");
    body.push_str("<article>");
    body.push_str("<header style=\"margin-bottom:2rem\">");
    body.push_str(&format!(
        "<h1 style=\"font-size:2rem;font-weight:600;line-height:1.25;margin:0\">{}</h1>",
        html_escape(&doc.title)
    ));
    body.push_str(&format!(
        "<p style=\"font-size:0.875rem;color:#71717a;margin:0.75rem 0 0\"><time datetime=\"{}\">{}</time> · <a href=\"/u/{}\">{}</a> · {}</p>",
        html_escape(&published_iso),
        html_escape(&published_date),
        html_escape(&doc.owner_id),
        html_escape(author_name),
        html_escape(&lang)
    ));
    if !doc.metadata.tags.is_empty() {
        body.push_str("<p style=\"font-size:0.8125rem;color:#52525b;margin:0.5rem 0 0\">");
        for (idx, tag) in doc.metadata.tags.iter().enumerate() {
            if idx > 0 {
                body.push_str(" · ");
            }
            body.push_str(&html_escape(tag));
        }
        body.push_str("</p>");
    }
    if !doc.metadata.summary.trim().is_empty() || !doc.metadata.key_points.is_empty() {
        body.push_str("<section aria-label=\"Summary\" style=\"margin-top:1.25rem;padding:1rem;border:1px solid #e4e4e7;border-radius:0.5rem\">");
        if !doc.metadata.summary.trim().is_empty() {
            body.push_str(&format!(
                "<p style=\"margin:0\">{}</p>",
                html_escape(doc.metadata.summary.trim())
            ));
        }
        if !doc.metadata.key_points.is_empty() {
            body.push_str("<ul style=\"margin:0.75rem 0 0;padding-left:1.25rem\">");
            for kp in &doc.metadata.key_points {
                if !kp.trim().is_empty() {
                    body.push_str(&format!("<li>{}</li>", html_escape(kp.trim())));
                }
            }
            body.push_str("</ul>");
        }
        body.push_str("</section>");
    }
    body.push_str("</header>");
    body.push_str("<section class=\"article-content\">");
    body.push_str(&render_markdown_to_safe_html(&doc.content));
    body.push_str("</section></article></main>");

    RenderedPage {
        status: 200,
        lang,
        title: format!("{} · {SITE_NAME}", doc.title),
        description,
        keywords: doc.metadata.tags.clone(),
        canonical_url,
        indexable: true,
        og_type: "article".to_owned(),
        og_image,
        published_time: Some(published_iso),
        article_tags: doc.metadata.tags.clone(),
        alternates,
        markdown_url: Some(md_url),
        json_ld: Some(json_ld),
        body_html: body,
    }
}

pub fn build_author_page(
    ctx: &SiteContext,
    profile: &PublicUserProfile,
    docs: &[PublicDocumentSummary],
) -> RenderedPage {
    let display_name = extract_author_display_name(
        profile.profile.as_ref().map(|p| p.title.as_str()),
        profile.profile.as_ref().map(|p| p.content.as_str()),
        &profile.owner_id,
    );
    let base_url = ctx.url(&format!("/u/{}", profile.owner_id));
    let (lang, canonical_url, alternates, description, same_as, profile_html) =
        if let Some(p) = &profile.profile {
            let langs = dedup_languages(&p.source_language, &p.available_languages);
            let effective_source = langs
                .first()
                .map(String::as_str)
                .unwrap_or(&p.source_language);
            let canonical = if p.is_translation_fallback {
                base_url.clone()
            } else {
                lang_query_url(&base_url, &p.language, effective_source)
            };
            let mut alts: Vec<AlternateLink> = langs
                .iter()
                .map(|l| AlternateLink {
                    hreflang: l.clone(),
                    href: lang_query_url(&base_url, l, effective_source),
                })
                .collect();
            alts.push(AlternateLink {
                hreflang: "x-default".to_owned(),
                href: base_url.clone(),
            });
            let desc = best_description(
                &p.metadata,
                &p.content,
                &format!("{display_name} — {SITE_NAME}"),
            );
            let same_as = extract_same_as_links(Some(&p.content));
            let html = render_markdown_to_safe_html(&p.content);
            let lang = if p.language.trim().is_empty() || p.language.eq_ignore_ascii_case("und") {
                "zh-CN".to_owned()
            } else {
                p.language.clone()
            };
            (lang, canonical, alts, desc, same_as, html)
        } else {
            (
                "zh-CN".to_owned(),
                base_url.clone(),
                vec![AlternateLink {
                    hreflang: "x-default".to_owned(),
                    href: base_url.clone(),
                }],
                format!("{display_name} on {SITE_NAME} ({} public articles)", docs.len()),
                Vec::new(),
                String::new(),
            )
        };

    let mut person = json!({
        "@type": "Person",
        "name": display_name,
        "url": canonical_url,
        "description": description
    });
    if !same_as.is_empty() {
        if let Value::Object(ref mut map) = person {
            map.insert("sameAs".to_owned(), json!(same_as));
        }
    }

    let json_ld = json!({
        "@context": "https://schema.org",
        "@type": "ProfilePage",
        "url": canonical_url,
        "name": format!("{display_name} · {SITE_NAME}"),
        "description": description,
        "mainEntity": person
    });

    let og_image = ctx.url(&crate::og::author_og_image_path(profile, docs, &lang));
    let md_url = ctx.url(&format!("/u/{}.md", profile.owner_id));
    let mut body = String::with_capacity(8192);
    body.push_str("<main style=\"max-width:56rem;margin:0 auto;padding:2rem 1.5rem;font-family:system-ui,-apple-system,sans-serif;line-height:1.7\">");
    body.push_str("<nav aria-label=\"Breadcrumb\" style=\"font-size:0.875rem;margin-bottom:1.5rem;display:flex;gap:1rem\">");
    body.push_str("<a href=\"/\">← Square</a>");
    body.push_str(&format!(
        "<a href=\"{}\">Markdown (.md)</a>",
        html_escape(&md_url)
    ));
    body.push_str("</nav>");
    body.push_str("<header style=\"margin-bottom:2rem\">");
    body.push_str(&format!(
        "<h1 style=\"font-size:2rem;font-weight:600;margin:0\">{}</h1>",
        html_escape(&display_name)
    ));
    if !profile_html.is_empty() {
        body.push_str("<section style=\"margin-top:1rem\">");
        body.push_str(&profile_html);
        body.push_str("</section>");
    }
    body.push_str("</header>");
    if !docs.is_empty() {
        body.push_str(&format!(
            "<section aria-label=\"Published Articles\"><h2>Published Articles ({})</h2>",
            docs.len()
        ));
        for doc in docs {
            let desc = best_description(&doc.metadata, "", "");
            let iso = format_rfc3339(doc.published_at);
            let date = format_date(doc.published_at);
            body.push_str("<article style=\"padding:1rem 0;border-top:1px solid #e4e4e7\">");
            body.push_str(&format!(
                "<h3 style=\"font-size:1.0625rem;margin:0\"><a href=\"/p/{}\">{}</a></h3>",
                html_escape(&doc.id),
                html_escape(&doc.title)
            ));
            body.push_str(&format!(
                "<p style=\"font-size:0.875rem;color:#71717a;margin:0.25rem 0\"><time datetime=\"{iso}\">{date}</time></p>"
            ));
            if !desc.is_empty() {
                body.push_str(&format!("<p style=\"margin:0.35rem 0 0\">{}</p>", html_escape(&desc)));
            }
            body.push_str("</article>");
        }
        body.push_str("</section>");
    }
    body.push_str("</main>");

    RenderedPage {
        status: 200,
        lang,
        title: format!("{display_name} · {SITE_NAME}"),
        description,
        keywords: vec![display_name, SITE_NAME.to_owned(), PUBLISHER_NAME.to_owned()],
        canonical_url,
        indexable: true,
        og_type: "profile".to_owned(),
        og_image,
        published_time: None,
        article_tags: Vec::new(),
        alternates,
        markdown_url: Some(md_url),
        json_ld: Some(json_ld),
        body_html: body,
    }
}

pub fn build_noindex_page(
    ctx: &SiteContext,
    status: u16,
    title: &str,
    description: &str,
    canonical_path: &str,
) -> RenderedPage {
    RenderedPage {
        status,
        lang: "en".to_owned(),
        title: format!("{title} · {SITE_NAME}"),
        description: description.to_owned(),
        keywords: Vec::new(),
        canonical_url: ctx.url(canonical_path),
        indexable: false,
        og_type: "website".to_owned(),
        og_image: ctx.default_og_image(),
        published_time: None,
        article_tags: Vec::new(),
        alternates: Vec::new(),
        markdown_url: None,
        json_ld: None,
        body_html: String::new(),
    }
}

pub fn inject_html_shell(template: &str, ctx: &SiteContext, page: &RenderedPage) -> String {
    let mut html = template.to_owned();

    // Update <html lang="...">
    if let Some(start) = html.find("<html") {
        if let Some(end_rel) = html[start..].find('>') {
            let end = start + end_rel + 1;
            html.replace_range(
                start..end,
                &format!("<html lang=\"{}\">", html_escape(&page.lang)),
            );
        }
    }

    // Replace <title>...</title>
    if let (Some(ts), Some(te)) = (html.find("<title>"), html.find("</title>")) {
        if te > ts {
            html.replace_range(
                ts..te + "</title>".len(),
                &format!("<title>{}</title>", html_escape(&page.title)),
            );
        }
    }

    // Remove existing static description / og / twitter / canonical tags inside template markers
    if let (Some(ms), Some(me)) = (
        html.find("<!-- SEO_HEAD_START -->"),
        html.find("<!-- SEO_HEAD_END -->"),
    ) {
        if me > ms {
            html.replace_range(ms..me + "<!-- SEO_HEAD_END -->".len(), "");
        }
    } else if let Some(ds) = html.find("<meta name=\"description\"") {
        if let Some(de_rel) = html[ds..].find('>') {
            html.replace_range(ds..ds + de_rel + 1, "");
        }
    }

    let head_block = build_head_tags(ctx, page);
    if let Some(head_close) = html.find("</head>") {
        html.insert_str(head_close, &head_block);
    }

    if !page.body_html.is_empty() {
        if let Some(root_pos) = html.find("<div id=\"root\"></div>") {
            let replacement = format!("<div id=\"root\">{}</div>", page.body_html);
            html.replace_range(root_pos..root_pos + "<div id=\"root\"></div>".len(), &replacement);
        }
    }

    html
}

fn build_head_tags(ctx: &SiteContext, page: &RenderedPage) -> String {
    let mut out = String::with_capacity(2048);
    let robots = ctx.robots_directive(page.indexable);

    out.push_str(&format!(
        "    <meta name=\"description\" content=\"{}\" />\n",
        html_escape(&page.description)
    ));
    out.push_str(&format!(
        "    <meta name=\"robots\" content=\"{}\" />\n",
        html_escape(robots)
    ));
    if !page.keywords.is_empty() {
        out.push_str(&format!(
            "    <meta name=\"keywords\" content=\"{}\" />\n",
            html_escape(&page.keywords.join(", "))
        ));
    }
    out.push_str(&format!(
        "    <link rel=\"canonical\" href=\"{}\" />\n",
        html_escape(&page.canonical_url)
    ));
    for alt in &page.alternates {
        out.push_str(&format!(
            "    <link rel=\"alternate\" hreflang=\"{}\" href=\"{}\" />\n",
            html_escape(&alt.hreflang),
            html_escape(&alt.href)
        ));
    }
    out.push_str(&format!(
        "    <link rel=\"alternate\" type=\"application/rss+xml\" title=\"{SITE_NAME} RSS Feed\" href=\"{}\" />\n",
        html_escape(&ctx.url("/feed.xml"))
    ));
    if let Some(md_url) = &page.markdown_url {
        out.push_str(&format!(
            "    <link rel=\"alternate\" type=\"text/markdown\" title=\"Markdown\" href=\"{}\" />\n",
            html_escape(md_url)
        ));
    }
    out.push_str(&format!(
        "    <meta property=\"og:site_name\" content=\"{SITE_NAME}\" />\n"
    ));
    out.push_str(&format!(
        "    <meta property=\"og:type\" content=\"{}\" />\n",
        html_escape(&page.og_type)
    ));
    out.push_str(&format!(
        "    <meta property=\"og:title\" content=\"{}\" />\n",
        html_escape(&page.title)
    ));
    out.push_str(&format!(
        "    <meta property=\"og:description\" content=\"{}\" />\n",
        html_escape(&page.description)
    ));
    out.push_str(&format!(
        "    <meta property=\"og:url\" content=\"{}\" />\n",
        html_escape(&page.canonical_url)
    ));
    out.push_str(&format!(
        "    <meta property=\"og:locale\" content=\"{}\" />\n",
        html_escape(&page.lang.replace('-', "_"))
    ));
    out.push_str(&format!(
        "    <meta property=\"og:image\" content=\"{}\" />\n",
        html_escape(&page.og_image)
    ));
    out.push_str("    <meta property=\"og:image:width\" content=\"1200\" />\n");
    out.push_str("    <meta property=\"og:image:height\" content=\"630\" />\n");
    out.push_str("    <meta property=\"og:image:type\" content=\"image/png\" />\n");
    out.push_str(&format!(
        "    <meta property=\"og:image:alt\" content=\"{}\" />\n",
        html_escape(&page.title)
    ));
    if let Some(pub_time) = &page.published_time {
        out.push_str(&format!(
            "    <meta property=\"article:published_time\" content=\"{}\" />\n",
            html_escape(pub_time)
        ));
    }
    for tag in &page.article_tags {
        if !tag.trim().is_empty() {
            out.push_str(&format!(
                "    <meta property=\"article:tag\" content=\"{}\" />\n",
                html_escape(tag.trim())
            ));
        }
    }
    out.push_str("    <meta name=\"twitter:card\" content=\"summary_large_image\" />\n");
    out.push_str(&format!(
        "    <meta name=\"twitter:title\" content=\"{}\" />\n",
        html_escape(&page.title)
    ));
    out.push_str(&format!(
        "    <meta name=\"twitter:description\" content=\"{}\" />\n",
        html_escape(&page.description)
    ));
    out.push_str(&format!(
        "    <meta name=\"twitter:image\" content=\"{}\" />\n",
        html_escape(&page.og_image)
    ));
    out.push_str(&format!(
        "    <meta name=\"twitter:image:alt\" content=\"{}\" />\n",
        html_escape(&page.title)
    ));
    if let Some(ld) = &page.json_ld {
        out.push_str("    <script type=\"application/ld+json\">");
        out.push_str(&json_ld_escape(ld));
        out.push_str("</script>\n");
    }
    out
}

/// Safe, zero-dependency Markdown -> semantic HTML renderer for SSR & RSS.
/// Never passes raw HTML through unescaped and rejects unsafe URL schemes.
pub fn render_markdown_to_safe_html(markdown: &str) -> String {
    let lines: Vec<&str> = markdown.lines().collect();
    let mut out = String::with_capacity(markdown.len() * 2);
    let mut i = 0;

    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Fenced code block
        if let Some(fence_rest) = trimmed.strip_prefix("```") {
            let lang = fence_rest.trim().split_whitespace().next().unwrap_or("");
            i += 1;
            let mut code = String::new();
            while i < lines.len() && !lines[i].trim().starts_with("```") {
                if !code.is_empty() {
                    code.push('\n');
                }
                code.push_str(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            if !lang.is_empty() && lang.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                out.push_str(&format!(
                    "<pre><code class=\"language-{lang}\">{}</code></pre>",
                    html_escape(&code)
                ));
            } else {
                out.push_str(&format!("<pre><code>{}</code></pre>", html_escape(&code)));
            }
            continue;
        }

        // Horizontal rule
        if is_hr(trimmed) {
            out.push_str("<hr />");
            i += 1;
            continue;
        }

        // ATX Heading
        if let Some((level, text)) = parse_heading(trimmed) {
            out.push_str(&format!(
                "<h{level}>{}</h{level}>",
                render_inline_markdown(text)
            ));
            i += 1;
            continue;
        }

        // GFM Table
        if i + 1 < lines.len() && is_table_header(trimmed, lines[i + 1].trim()) {
            let headers = split_table_row(trimmed);
            i += 2;
            out.push_str("<table><thead><tr>");
            for cell in headers {
                out.push_str(&format!("<th>{}</th>", render_inline_markdown(cell)));
            }
            out.push_str("</tr></thead><tbody>");
            while i < lines.len() && lines[i].trim().contains('|') && !lines[i].trim().is_empty() {
                let cells = split_table_row(lines[i].trim());
                out.push_str("<tr>");
                for cell in cells {
                    out.push_str(&format!("<td>{}</td>", render_inline_markdown(cell)));
                }
                out.push_str("</tr>");
                i += 1;
            }
            out.push_str("</tbody></table>");
            continue;
        }

        // Blockquote
        if trimmed.starts_with('>') {
            let mut quote_lines = Vec::new();
            while i < lines.len() {
                let t = lines[i].trim();
                if let Some(rest) = t.strip_prefix('>') {
                    quote_lines.push(rest.trim_start());
                    i += 1;
                } else {
                    break;
                }
            }
            out.push_str("<blockquote>");
            out.push_str(&render_markdown_to_safe_html(&quote_lines.join("\n")));
            out.push_str("</blockquote>");
            continue;
        }

        // Unordered list
        if parse_ul_item(trimmed).is_some() {
            out.push_str("<ul>");
            while i < lines.len() {
                if let Some(item) = parse_ul_item(lines[i].trim()) {
                    out.push_str(&format!("<li>{}</li>", render_inline_markdown(item)));
                    i += 1;
                } else {
                    break;
                }
            }
            out.push_str("</ul>");
            continue;
        }

        // Ordered list
        if parse_ol_item(trimmed).is_some() {
            out.push_str("<ol>");
            while i < lines.len() {
                if let Some(item) = parse_ol_item(lines[i].trim()) {
                    out.push_str(&format!("<li>{}</li>", render_inline_markdown(item)));
                    i += 1;
                } else {
                    break;
                }
            }
            out.push_str("</ol>");
            continue;
        }

        // Paragraph
        let mut para = Vec::new();
        while i < lines.len() {
            let t = lines[i].trim();
            if t.is_empty()
                || t.starts_with("```")
                || t.starts_with('>')
                || is_hr(t)
                || parse_heading(t).is_some()
                || parse_ul_item(t).is_some()
                || parse_ol_item(t).is_some()
            {
                break;
            }
            para.push(t);
            i += 1;
        }
        out.push_str(&format!(
            "<p>{}</p>",
            render_inline_markdown(&para.join(" "))
        ));
    }

    out
}

fn is_hr(line: &str) -> bool {
    if line.len() < 3 {
        return false;
    }
    let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    compact.len() >= 3
        && (compact.chars().all(|c| c == '-')
            || compact.chars().all(|c| c == '*')
            || compact.chars().all(|c| c == '_'))
}

fn parse_heading(line: &str) -> Option<(u8, &str)> {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &line[hashes..];
    if !rest.starts_with(' ') && !rest.is_empty() {
        return None;
    }
    // Shift h1 inside article body down to h2 so the page keeps a single <h1>
    let level = (hashes as u8).saturating_add(1).min(6);
    Some((level, rest.trim().trim_end_matches('#').trim()))
}

fn parse_ul_item(line: &str) -> Option<&str> {
    line.strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .or_else(|| line.strip_prefix("+ "))
}

fn parse_ol_item(line: &str) -> Option<&str> {
    let digits = line.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits == 0 || digits > 4 {
        return None;
    }
    let rest = &line[digits..];
    rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") "))
}

fn is_table_header(header: &str, divider: &str) -> bool {
    if !header.contains('|') || !divider.contains('|') {
        return false;
    }
    let cells = split_table_row(divider);
    !cells.is_empty()
        && cells.iter().all(|c| {
            let t = c.trim();
            !t.is_empty() && t.chars().all(|ch| ch == '-' || ch == ':' || ch.is_whitespace())
                && t.contains('-')
        })
}

fn split_table_row(line: &str) -> Vec<&str> {
    let trimmed = line.trim().trim_start_matches('|').trim_end_matches('|');
    trimmed.split('|').map(str::trim).collect()
}

fn is_safe_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("mailto:")
        || lower.starts_with('/')
        || lower.starts_with('#')
}

fn render_inline_markdown(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 32);
    let mut i = 0;

    while i < chars.len() {
        // Inline code
        if chars[i] == '`' {
            if let Some(end) = chars[i + 1..].iter().position(|&c| c == '`') {
                let code: String = chars[i + 1..i + 1 + end].iter().collect();
                out.push_str("<code>");
                out.push_str(&html_escape(&code));
                out.push_str("</code>");
                i = i + 2 + end;
                continue;
            }
        }

        // Image ![alt](url)
        if chars[i] == '!' && i + 1 < chars.len() && chars[i + 1] == '[' {
            if let Some((alt, url, next_i)) = parse_link_at(&chars, i + 1) {
                if is_safe_url(&url) {
                    out.push_str(&format!(
                        "<img src=\"{}\" alt=\"{}\" loading=\"lazy\" decoding=\"async\" />",
                        html_escape(&url),
                        html_escape(&alt)
                    ));
                }
                i = next_i;
                continue;
            }
        }

        // Link [label](url)
        if chars[i] == '[' {
            if let Some((label, url, next_i)) = parse_link_at(&chars, i) {
                if is_safe_url(&url) {
                    out.push_str(&format!(
                        "<a href=\"{}\">{}</a>",
                        html_escape(&url),
                        render_inline_markdown(&label)
                    ));
                } else {
                    out.push_str(&html_escape(&label));
                }
                i = next_i;
                continue;
            }
        }

        // Bold **...**
        if i + 1 < chars.len() && chars[i] == '*' && chars[i + 1] == '*' {
            if let Some(end) = find_double(&chars, i + 2, '*') {
                let inner: String = chars[i + 2..end].iter().collect();
                out.push_str("<strong>");
                out.push_str(&render_inline_markdown(&inner));
                out.push_str("</strong>");
                i = end + 2;
                continue;
            }
        }

        // Strikethrough ~~...~~
        if i + 1 < chars.len() && chars[i] == '~' && chars[i + 1] == '~' {
            if let Some(end) = find_double(&chars, i + 2, '~') {
                let inner: String = chars[i + 2..end].iter().collect();
                out.push_str("<del>");
                out.push_str(&render_inline_markdown(&inner));
                out.push_str("</del>");
                i = end + 2;
                continue;
            }
        }

        // Italic *...*
        if chars[i] == '*' && (i + 1 < chars.len() && chars[i + 1] != ' ') {
            if let Some(end) = chars[i + 1..].iter().position(|&c| c == '*') {
                let end_idx = i + 1 + end;
                if end > 0 && chars[end_idx - 1] != ' ' {
                    let inner: String = chars[i + 1..end_idx].iter().collect();
                    out.push_str("<em>");
                    out.push_str(&render_inline_markdown(&inner));
                    out.push_str("</em>");
                    i = end_idx + 1;
                    continue;
                }
            }
        }

        match chars[i] {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            ch => out.push(ch),
        }
        i += 1;
    }

    out
}

fn parse_link_at(chars: &[char], open_bracket: usize) -> Option<(String, String, usize)> {
    let mut j = open_bracket + 1;
    while j < chars.len() && chars[j] != ']' {
        j += 1;
    }
    if j + 1 >= chars.len() || chars[j + 1] != '(' {
        return None;
    }
    let mut k = j + 2;
    let mut depth = 1usize;
    while k < chars.len() && depth > 0 {
        if chars[k] == '(' {
            depth += 1;
        } else if chars[k] == ')' {
            depth -= 1;
        }
        k += 1;
    }
    if depth != 0 {
        return None;
    }
    let label: String = chars[open_bracket + 1..j].iter().collect();
    let raw_dest: String = chars[j + 2..k - 1].iter().collect();
    let dest = raw_dest.split_whitespace().next().unwrap_or("").to_owned();
    Some((label, dest, k))
}

fn find_double(chars: &[char], start: usize, marker: char) -> Option<usize> {
    let mut i = start;
    while i + 1 < chars.len() {
        if chars[i] == marker && chars[i + 1] == marker {
            return Some(i);
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::DocumentViewStats;

    fn sample_ctx() -> SiteContext {
        SiteContext::from_request("https://docs.ntnl.io", "docs.ntnl.io")
    }

    fn legacy_ctx() -> SiteContext {
        SiteContext::from_request("https://docs.ntnl.io", "ctx.ntnl.io")
    }

    fn sample_detail() -> PublicDocumentDetail {
        PublicDocumentDetail {
            id: "91123a62-68d4-4212-8ca6-2479770e9a05".to_owned(),
            owner_id: "031a393d-8a0a-4ca0-8cb1-313e0d71dfa9".to_owned(),
            title: "Agent 上下文分层 </script><script>alert(1)</script>".to_owned(),
            content: "# Intro\n\nSee [NTNL](https://www.ntnl.io) and ![diagram](https://ctx.ntnl.io/media/abc123).\n\n- Point **one**\n- `code` <img src=x onerror=alert(1)>\n\n```rust\nfn main() {}\n```\n".to_owned(),
            source_language: "zh-CN".to_owned(),
            language: "zh-CN".to_owned(),
            visibility: "public".to_owned(),
            available_languages: vec!["zh-CN".to_owned(), "en-US".to_owned(), "zh-CN".to_owned()],
            metadata: PublishedMetadata {
                description: "提出 Agent 上下文分层体系。".to_owned(),
                summary: "受控上下文分为手册、便签和档案。".to_owned(),
                tags: vec!["Agent".to_owned(), "上下文工程".to_owned()],
                key_points: vec!["区分受控与非受控".to_owned()],
                audience: "AI Agent 开发者".to_owned(),
                ..Default::default()
            },
            is_metadata_fallback: false,
            metadata_status: None,
            requested_language: None,
            translation_status: None,
            is_translation_fallback: false,
            published_at: 1793153697,
            views: DocumentViewStats::default(),
        }
    }

    #[test]
    fn prefers_markdown_negotiation_respects_q_values() {
        assert!(prefers_markdown(Some("text/markdown")));
        assert!(prefers_markdown(Some("text/markdown, text/html;q=0.8")));
        assert!(prefers_markdown(Some("text/html;q=0.5, text/markdown;q=0.9")));
        assert!(!prefers_markdown(Some(
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"
        )));
        assert!(!prefers_markdown(Some("text/html, text/markdown;q=0.5")));
        assert!(!prefers_markdown(Some("text/markdown;q=0")));
        assert!(!prefers_markdown(None));
    }

    #[test]
    fn robots_txt_differs_between_canonical_and_legacy_hosts() {
        let canonical = render_robots_txt(&sample_ctx());
        assert!(canonical.contains("Allow: /p/"));
        assert!(canonical.contains("Disallow: /api/v1/"));
        assert!(canonical.contains("Sitemap: https://docs.ntnl.io/sitemap.xml"));

        let legacy = render_robots_txt(&legacy_ctx());
        assert!(legacy.contains("Allow: /media/"));
        assert!(legacy.contains("Disallow: /"));
        assert!(legacy.contains("Sitemap: https://docs.ntnl.io/sitemap.xml"));
    }

    #[test]
    fn sitemap_deduplicates_languages_and_emits_hreflang_cluster() {
        let data = SitemapData {
            documents: vec![SitemapDocument {
                id: "doc-1".to_owned(),
                published_at: 1793153697,
                source_language: "zh-CN".to_owned(),
                available_languages: vec!["zh-CN".to_owned(), "en-US".to_owned(), "zh-CN".to_owned()],
            }],
            authors: vec![SitemapAuthor {
                owner_id: "owner-1".to_owned(),
                last_modified: 1793153697,
                source_language: Some("zh-CN".to_owned()),
                available_languages: vec!["zh-CN".to_owned(), "en-US".to_owned()],
            }],
        };
        let xml = render_sitemap_xml(&sample_ctx(), &data);
        assert!(xml.contains("<loc>https://docs.ntnl.io/p/doc-1</loc>"));
        assert!(xml.contains("<loc>https://docs.ntnl.io/p/doc-1?lang=en-US</loc>"));
        assert!(xml.contains("hreflang=\"zh-CN\" href=\"https://docs.ntnl.io/p/doc-1\""));
        assert!(xml.contains("hreflang=\"en-US\" href=\"https://docs.ntnl.io/p/doc-1?lang=en-US\""));
        assert!(xml.contains("hreflang=\"x-default\" href=\"https://docs.ntnl.io/p/doc-1\""));
        assert!(xml.contains("<loc>https://docs.ntnl.io/u/owner-1</loc>"));
    }

    #[test]
    fn html_injection_escapes_xss_and_json_ld_closing_script() {
        let template = "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta name=\"description\" content=\"old\" />\n<title>Old</title>\n</head>\n<body>\n<div id=\"root\"></div>\n</body>\n</html>";
        let page = build_document_page(&sample_ctx(), &sample_detail(), "CZ (zccz14)");
        let rendered = inject_html_shell(template, &sample_ctx(), &page);

        assert!(rendered.contains("<html lang=\"zh-CN\">"));
        assert!(rendered.contains("rel=\"canonical\" href=\"https://docs.ntnl.io/p/91123a62-68d4-4212-8ca6-2479770e9a05\""));
        assert!(rendered.contains("property=\"og:image\" content=\"https://docs.ntnl.io/og/p/91123a62-68d4-4212-8ca6-2479770e9a05.png?v="));
        assert!(rendered.contains("property=\"og:image:width\" content=\"1200\""));
        assert!(rendered.contains("property=\"og:image:height\" content=\"630\""));
        assert!(rendered.contains("type=\"application/ld+json\""));
        assert!(!rendered.contains("<script>alert(1)</script>"));
        assert!(!rendered.contains("<img src=x onerror=alert(1)>"));
        assert!(rendered.contains("rel=\"alternate\" type=\"text/markdown\""));
        assert!(rendered.contains("hreflang=\"en-US\""));
        assert!(rendered.contains("受控上下文分为手册、便签和档案。"));
    }

    #[test]
    fn legacy_host_gets_noindex_and_canonical_to_docs_ntnl_io() {
        let template = "<!doctype html><html lang=\"en\"><head><title>Old</title></head><body><div id=\"root\"></div></body></html>";
        let ctx = legacy_ctx();
        let page = build_document_page(&ctx, &sample_detail(), "CZ");
        let rendered = inject_html_shell(template, &ctx, &page);
        assert!(rendered.contains("<meta name=\"robots\" content=\"noindex, follow\" />"));
        assert!(rendered.contains("rel=\"canonical\" href=\"https://docs.ntnl.io/p/91123a62-68d4-4212-8ca6-2479770e9a05\""));
        assert_eq!(ctx.x_robots_tag(true), Some("noindex, follow"));
    }

    #[test]
    fn markdown_renderer_blocks_javascript_urls_and_renders_tables() {
        let md = "[bad](javascript:alert(1)) [ok](https://docs.ntnl.io)\n\n| A | B |\n|---|---|\n| 1 | **2** |\n";
        let html = render_markdown_to_safe_html(md);
        assert!(!html.contains("javascript:"));
        assert!(html.contains("<a href=\"https://docs.ntnl.io\">ok</a>"));
        assert!(html.contains("<table><thead><tr><th>A</th><th>B</th></tr></thead><tbody><tr><td>1</td><td><strong>2</strong></td></tr></tbody></table>"));
    }

    #[test]
    fn document_markdown_contains_frontmatter_summary_and_body() {
        let md = render_document_markdown(&sample_ctx(), &sample_detail(), Some("CZ (zccz14)"));
        assert!(md.starts_with("---\n"));
        assert!(md.contains("canonical: \"https://docs.ntnl.io/p/91123a62-68d4-4212-8ca6-2479770e9a05\""));
        assert!(md.contains("available_languages: [\"zh-CN\", \"en-US\"]"));
        assert!(md.contains("## Summary"));
        assert!(md.contains("## Key Points"));
    }

    #[test]
    fn author_name_and_same_as_extraction() {
        let content = "你好，这里是 `CZ`，或者 `zccz14`。\n\n[NTNL](https://github.com/No-Trade-No-Life/) 的创始人。";
        assert_eq!(
            extract_author_display_name(Some("Profile"), Some(content), "031a393d"),
            "CZ (zccz14)"
        );
        assert_eq!(
            extract_same_as_links(Some(content)),
            vec!["https://github.com/No-Trade-No-Life/".to_owned()]
        );
    }

    #[test]
    fn rss_feed_is_valid_xml_and_escapes_cdata() {
        assert_eq!(cdata_escape("a]]>b"), "a]]]]><![CDATA[>b");
        let docs = vec![PublicDocumentFull {
            id: "doc-1".to_owned(),
            owner_id: "owner-1".to_owned(),
            title: "Test & <Article>".to_owned(),
            content: "Hello ]]> **world**".to_owned(),
            source_language: "zh-CN".to_owned(),
            language: "zh-CN".to_owned(),
            available_languages: vec!["zh-CN".to_owned()],
            metadata: PublishedMetadata {
                description: "Desc & more".to_owned(),
                tags: vec!["Rust".to_owned()],
                ..Default::default()
            },
            published_at: 1793153697,
        }];
        let xml = render_rss_xml(&sample_ctx(), &docs, None);
        assert!(xml.contains("<rss version=\"2.0\""));
        assert!(xml.contains("<title>Test &amp; &lt;Article&gt;</title>"));
        assert!(xml.contains("]]&gt;"));
        assert!(xml.contains("<strong>world</strong>"));
        assert!(xml.contains("<category>Rust</category>"));
    }

    #[test]
    fn llms_txt_and_full_corpus_include_authors_and_bilingual_links() {
        let authors = vec![PublicAuthorSummary {
            owner_id: "owner-1".to_owned(),
            display_name: "CZ (zccz14)".to_owned(),
            description: "Quant & AI builder".to_owned(),
            profile_content: Some("Hello from `CZ`.".to_owned()),
            article_count: 1,
            latest_published_at: 1793153697,
            available_languages: vec!["zh-CN".to_owned(), "en-US".to_owned()],
        }];
        let index_entries = vec![PublicDocumentIndexEntry {
            summary: PublicDocumentSummary {
                id: "doc-1".to_owned(),
                owner_id: "owner-1".to_owned(),
                title: "上下文分层".to_owned(),
                metadata: PublishedMetadata {
                    description: "核心架构总结".to_owned(),
                    tags: vec!["Agent".to_owned()],
                    ..Default::default()
                },
                language: "zh-CN".to_owned(),
                is_metadata_fallback: false,
                metadata_status: None,
                published_at: 1793153697,
            },
            source_language: "zh-CN".to_owned(),
            available_languages: vec!["zh-CN".to_owned(), "en-US".to_owned()],
        }];
        let llms = render_llms_txt(&sample_ctx(), &authors, &index_entries);
        assert!(llms.contains("# Docs (docs.ntnl.io)"));
        assert!(llms.contains("https://docs.ntnl.io/llms-full.txt"));
        assert!(llms.contains("[CZ (zccz14)](https://docs.ntnl.io/u/owner-1.md)"));
        assert!(llms.contains("https://docs.ntnl.io/p/doc-1.md?lang=en-US"));

        let full_docs = vec![PublicDocumentFull {
            id: "doc-1".to_owned(),
            owner_id: "owner-1".to_owned(),
            title: "上下文分层".to_owned(),
            content: "Body paragraph".to_owned(),
            source_language: "zh-CN".to_owned(),
            language: "zh-CN".to_owned(),
            available_languages: vec!["zh-CN".to_owned(), "en-US".to_owned()],
            metadata: PublishedMetadata {
                summary: "One paragraph summary".to_owned(),
                key_points: vec!["Key 1".to_owned()],
                ..Default::default()
            },
            published_at: 1793153697,
        }];
        let full = render_llms_full_txt(&sample_ctx(), &authors, &full_docs, None);
        assert!(full.contains("Author: https://docs.ntnl.io/u/owner-1"));
        assert!(full.contains("#### Summary"));
        assert!(full.contains("Body paragraph"));
    }

    #[test]
    fn home_and_author_pages_generate_structured_data_and_links() {
        let index_entries = vec![PublicDocumentIndexEntry {
            summary: PublicDocumentSummary {
                id: "doc-1".to_owned(),
                owner_id: "owner-1".to_owned(),
                title: "First Post".to_owned(),
                metadata: PublishedMetadata {
                    description: "Post description".to_owned(),
                    tags: vec!["AI".to_owned()],
                    ..Default::default()
                },
                language: "zh-CN".to_owned(),
                is_metadata_fallback: false,
                metadata_status: None,
                published_at: 1793153697,
            },
            source_language: "zh-CN".to_owned(),
            available_languages: vec!["zh-CN".to_owned()],
        }];
        let home = build_home_page(&sample_ctx(), &index_entries, None);
        assert_eq!(home.status, 200);
        assert_eq!(home.canonical_url, "https://docs.ntnl.io/");
        assert!(home.body_html.contains("href=\"/p/doc-1\""));
        assert!(home.json_ld.as_ref().unwrap().to_string().contains("ItemList"));

        let profile = PublicUserProfile {
            owner_id: "owner-1".to_owned(),
            profile: None,
            published_article_dates: vec![1793153697],
        };
        let author = build_author_page(&sample_ctx(), &profile, &[index_entries[0].summary.clone()]);
        assert_eq!(author.status, 200);
        assert_eq!(author.canonical_url, "https://docs.ntnl.io/u/owner-1");
        assert!(author.body_html.contains("href=\"/p/doc-1\""));
        assert!(author.json_ld.as_ref().unwrap().to_string().contains("ProfilePage"));
    }
}
