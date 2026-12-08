//! Dynamic 1200x630 PNG social card (Open Graph / Twitter Card) renderer.
//!
//! Renders dark editorial cards with author avatar & bio (from Linkit),
//! Docs brand mark, article title, summary/abstract, tags, and date.
//! Fonts are fetched on-demand via Google Fonts `text=` subsetting (~25 KB TTF)
//! and rendered PNGs are cached in R2 (`MEDIA` bucket) keyed by content + avatar hash.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::io::Cursor;

use ab_glyph::{Font, FontVec, GlyphId, PxScale, ScaleFont};
use image::{imageops, DynamicImage, ImageFormat, Rgba, RgbaImage};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use worker::*;

use crate::db::Db;
use crate::models::{PublishedMetadata, PublicDocumentDetail, PublicDocumentSummary, PublicUserProfile};
use crate::seo::{self, SiteContext};

pub const OG_WIDTH: u32 = 1200;
pub const OG_HEIGHT: u32 = 630;
pub const OG_RENDERER_VERSION: &str = "og-v1";

const LINKIT_BASE_URL: &str = "https://linkit.ntnl.io";
const LINKIT_PROFILE_TTL_SECONDS: i64 = 600;
const MAX_AVATAR_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize)]
pub struct LinkitProfile {
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub intro: String,
    #[serde(default)]
    pub avatar_url: String,
}

struct CachedProfile {
    fetched_at: i64,
    profile: Option<LinkitProfile>,
}

thread_local! {
    static LINKIT_PROFILE_CACHE: RefCell<HashMap<String, CachedProfile>> = RefCell::new(HashMap::new());
}

pub struct ArticleCardInput<'a> {
    pub title: &'a str,
    pub summary: &'a str,
    pub tags: &'a [String],
    pub date: &'a str,
    pub author_name: &'a str,
    pub author_intro: &'a str,
    pub lang: &'a str,
    pub site_host: &'a str,
    pub avatar_bytes: Option<&'a [u8]>,
}

pub struct AuthorCardInput<'a> {
    pub author_name: &'a str,
    pub author_intro: &'a str,
    pub bio: &'a str,
    pub article_count: usize,
    pub tags: &'a [String],
    pub lang: &'a str,
    pub site_host: &'a str,
    pub avatar_bytes: Option<&'a [u8]>,
}

pub struct FontPair {
    pub regular: FontVec,
    pub bold: FontVec,
}

impl FontPair {
    pub fn from_bytes(regular: Vec<u8>, bold: Vec<u8>) -> std::result::Result<Self, String> {
        let reg = FontVec::try_from_vec(regular.clone()).map_err(|e| format!("invalid regular font: {e}"))?;
        let bld = FontVec::try_from_vec(bold)
            .or_else(|_| FontVec::try_from_vec(regular))
            .map_err(|e| format!("invalid bold font: {e}"))?;
        Ok(Self { regular: reg, bold: bld })
    }
}

pub fn pick_article_summary(metadata: &PublishedMetadata, markdown: &str) -> String {
    for candidate in [&metadata.short_summary, &metadata.description, &metadata.summary] {
        let cleaned = normalize_whitespace(candidate);
        if !cleaned.is_empty() {
            return cleaned;
        }
    }
    let plain = normalize_whitespace(&seo::markdown_to_plain_text(markdown));
    if !plain.is_empty() {
        return plain;
    }
    "AI-native Markdown publishing & knowledge base.".to_owned()
}

pub fn pick_article_date(metadata: &PublishedMetadata, published_at: i64) -> String {
    let inferred = metadata.inferred_date.trim();
    if !inferred.is_empty() && inferred.len() <= 20 {
        return inferred.to_owned();
    }
    seo::format_date(published_at)
}

pub fn short_sha256_hex(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part.as_bytes());
        hasher.update([0u8]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(16);
    for b in &digest[..8] {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub fn article_og_image_path(doc: &PublicDocumentDetail, lang: &str) -> String {
    let summary = pick_article_summary(&doc.metadata, &doc.content);
    let date = pick_article_date(&doc.metadata, doc.published_at);
    let tags_joined = doc.metadata.tags.join(",");
    let pub_ts = doc.published_at.to_string();
    let hash = short_sha256_hex(&[
        OG_RENDERER_VERSION,
        &doc.id,
        lang,
        &doc.title,
        &summary,
        &tags_joined,
        &date,
        &pub_ts,
    ]);
    let effective_source = if doc.source_language.trim().is_empty() || doc.source_language.eq_ignore_ascii_case("und") {
        "zh-CN"
    } else {
        doc.source_language.as_str()
    };
    if !lang.is_empty() && !lang.eq_ignore_ascii_case(effective_source) {
        format!("/og/p/{}.png?lang={}&v={hash}", doc.id, percent_encode_query(lang))
    } else {
        format!("/og/p/{}.png?v={hash}", doc.id)
    }
}

pub fn author_og_image_path(profile: &PublicUserProfile, docs: &[PublicDocumentSummary], lang: &str) -> String {
    let title = profile.profile.as_ref().map(|p| p.title.as_str()).unwrap_or("");
    let desc = profile
        .profile
        .as_ref()
        .map(|p| pick_article_summary(&p.metadata, &p.content))
        .unwrap_or_default();
    let count = docs.len().to_string();
    let hash = short_sha256_hex(&[OG_RENDERER_VERSION, &profile.owner_id, lang, title, &desc, &count]);
    if !lang.is_empty() && !lang.eq_ignore_ascii_case("zh-CN") {
        format!(
            "/og/u/{}.png?lang={}&v={hash}",
            profile.owner_id,
            percent_encode_query(lang)
        )
    } else {
        format!("/og/u/{}.png?v={hash}", profile.owner_id)
    }
}

fn normalize_whitespace(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;
    for ch in input.chars() {
        if ch.is_whitespace() || ch.is_control() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out.trim().to_owned()
}

fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn collect_unique_chars(texts: &[&str]) -> String {
    let mut set = BTreeSet::new();
    for ch in "…·•-_/|.,:!?()[]0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyzDocsNTNL公开文章篇作者发布于".chars() {
        set.insert(ch);
    }
    for s in texts {
        for ch in s.chars() {
            if !ch.is_control() && !ch.is_whitespace() {
                set.insert(ch);
            }
        }
    }
    set.into_iter().collect()
}

fn is_cjk(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x2E80..=0x2FFF
            | 0x3000..=0x30FF
            | 0x31F0..=0x31FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0xFF00..=0xFFEF
    )
}

fn is_closing_punct(ch: char) -> bool {
    matches!(
        ch,
        '，' | '。' | '、' | '：' | '；' | '！' | '？' | '）' | '》' | '】' | '」' | '』' | '”' | '’'
            | ',' | '.' | ':' | ';' | '!' | '?' | ')' | ']' | '}' | '%' | '·'
    )
}

fn is_opening_punct(ch: char) -> bool {
    matches!(ch, '（' | '《' | '【' | '「' | '『' | '“' | '‘' | '(' | '[' | '{')
}

fn resolve_glyph<'a>(primary: &'a FontVec, fallback: &'a FontVec, ch: char) -> Option<(&'a FontVec, GlyphId)> {
    let gid = primary.glyph_id(ch);
    if gid.0 != 0 {
        return Some((primary, gid));
    }
    let fgid = fallback.glyph_id(ch);
    if fgid.0 != 0 {
        return Some((fallback, fgid));
    }
    None
}

fn measure_text(primary: &FontVec, fallback: &FontVec, scale: f32, text: &str) -> f32 {
    let px = PxScale::from(scale);
    let mut width = 0.0f32;
    let mut prev: Option<(usize, GlyphId)> = None;
    for ch in text.chars() {
        if ch == ' ' {
            let sp = primary.as_scaled(px).h_advance(primary.glyph_id(' '));
            width += if sp > 0.0 { sp } else { scale * 0.28 };
            prev = None;
            continue;
        }
        let Some((font, gid)) = resolve_glyph(primary, fallback, ch) else {
            continue;
        };
        let font_id = font as *const FontVec as usize;
        let scaled = font.as_scaled(px);
        if let Some((prev_font, prev_gid)) = prev {
            if prev_font == font_id {
                width += scaled.kern(prev_gid, gid);
            }
        }
        width += scaled.h_advance(gid);
        prev = Some((font_id, gid));
    }
    width
}

fn tokenize_for_wrap(text: &str) -> Vec<String> {
    let cleaned = normalize_whitespace(text);
    let chars: Vec<char> = cleaned.chars().collect();
    let mut tokens: Vec<String> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == ' ' {
            tokens.push(" ".to_owned());
            i += 1;
            continue;
        }
        if is_cjk(ch) {
            let mut unit = String::new();
            unit.push(ch);
            i += 1;
            // Glue opening punctuation to next char or closing punctuation to this char
            if is_opening_punct(ch) && i < chars.len() && chars[i] != ' ' {
                unit.push(chars[i]);
                i += 1;
            }
            while i < chars.len() && is_closing_punct(chars[i]) {
                unit.push(chars[i]);
                i += 1;
            }
            tokens.push(unit);
        } else {
            let mut word = String::new();
            while i < chars.len() && chars[i] != ' ' && !is_cjk(chars[i]) {
                word.push(chars[i]);
                i += 1;
            }
            while i < chars.len() && is_closing_punct(chars[i]) {
                word.push(chars[i]);
                i += 1;
            }
            tokens.push(word);
        }
    }
    tokens
}

fn truncate_line_to_fit(primary: &FontVec, fallback: &FontVec, scale: f32, text: &str, max_width: f32) -> String {
    let trimmed = text.trim_end();
    if measure_text(primary, fallback, scale, trimmed) <= max_width {
        return trimmed.to_owned();
    }
    let ellipsis = "…";
    let mut chars: Vec<char> = trimmed.chars().collect();
    while !chars.is_empty() {
        let mut candidate: String = chars.iter().collect();
        while candidate.ends_with(|c: char| c.is_whitespace() || is_closing_punct(c) || is_opening_punct(c)) {
            candidate.pop();
        }
        candidate.push_str(ellipsis);
        if measure_text(primary, fallback, scale, &candidate) <= max_width {
            return candidate;
        }
        chars.pop();
    }
    ellipsis.to_owned()
}

fn wrap_text(
    primary: &FontVec,
    fallback: &FontVec,
    scale: f32,
    text: &str,
    max_width: f32,
    max_lines: usize,
) -> (Vec<String>, bool) {
    if max_lines == 0 {
        return (Vec::new(), !text.trim().is_empty());
    }
    let tokens = tokenize_for_wrap(text);
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut overflowed = false;

    for (idx, token) in tokens.iter().enumerate() {
        if token == " " && current.is_empty() {
            continue;
        }
        let candidate = if current.is_empty() {
            token.clone()
        } else {
            format!("{current}{token}")
        };
        if measure_text(primary, fallback, scale, &candidate) <= max_width {
            current = candidate;
            continue;
        }
        if current.is_empty() {
            // Single token wider than max_width: break by char
            let mut piece = String::new();
            let mut rem = String::new();
            for ch in token.chars() {
                let mut next = piece.clone();
                next.push(ch);
                if rem.is_empty() && (piece.is_empty() || measure_text(primary, fallback, scale, &next) <= max_width) {
                    piece = next;
                } else {
                    rem.push(ch);
                }
            }
            lines.push(piece);
            if lines.len() >= max_lines {
                overflowed = !rem.is_empty() || idx + 1 < tokens.len();
                current.clear();
                break;
            }
            current = rem;
        } else {
            lines.push(current.trim_end().to_owned());
            if lines.len() >= max_lines {
                overflowed = true;
                current.clear();
                break;
            }
            current = if token == " " { String::new() } else { token.clone() };
        }
    }

    if !current.trim().is_empty() {
        if lines.len() < max_lines {
            lines.push(current.trim_end().to_owned());
        } else {
            overflowed = true;
        }
    }

    if overflowed {
        if let Some(last) = lines.last_mut() {
            // Re-append ellipsis cleanly inside max_width
            let with_dots = format!("{}…", last.trim_end());
            *last = if measure_text(primary, fallback, scale, &with_dots) <= max_width {
                with_dots
            } else {
                truncate_line_to_fit(primary, fallback, scale, last, max_width)
            };
        }
    }

    (lines, overflowed)
}

#[inline]
fn blend_pixel(img: &mut RgbaImage, x: i32, y: i32, color: [u8; 3], alpha: f32) {
    if x < 0 || y < 0 || x >= img.width() as i32 || y >= img.height() as i32 || alpha <= 0.001 {
        return;
    }
    let a = alpha.clamp(0.0, 1.0);
    let p = img.get_pixel_mut(x as u32, y as u32);
    let inv = 1.0 - a;
    p[0] = (color[0] as f32 * a + p[0] as f32 * inv + 0.5) as u8;
    p[1] = (color[1] as f32 * a + p[1] as f32 * inv + 0.5) as u8;
    p[2] = (color[2] as f32 * a + p[2] as f32 * inv + 0.5) as u8;
    p[3] = 255;
}

fn draw_text(
    img: &mut RgbaImage,
    primary: &FontVec,
    fallback: &FontVec,
    scale: f32,
    x: f32,
    y_top: f32,
    color: [u8; 3],
    text: &str,
) -> f32 {
    let px = PxScale::from(scale);
    let baseline = y_top + primary.as_scaled(px).ascent();
    let mut cursor_x = x;
    let mut prev: Option<(usize, GlyphId)> = None;

    for ch in text.chars() {
        if ch == ' ' {
            let sp = primary.as_scaled(px).h_advance(primary.glyph_id(' '));
            cursor_x += if sp > 0.0 { sp } else { scale * 0.28 };
            prev = None;
            continue;
        }
        let Some((font, gid)) = resolve_glyph(primary, fallback, ch) else {
            continue;
        };
        let font_id = font as *const FontVec as usize;
        let scaled = font.as_scaled(px);
        if let Some((prev_font, prev_gid)) = prev {
            if prev_font == font_id {
                cursor_x += scaled.kern(prev_gid, gid);
            }
        }
        let glyph = gid.with_scale_and_position(px, ab_glyph::point(cursor_x, baseline));
        if let Some(outlined) = font.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            let bx = bounds.min.x.floor() as i32;
            let by = bounds.min.y.floor() as i32;
            outlined.draw(|gx, gy, cov| {
                if cov > 0.004 {
                    blend_pixel(img, bx + gx as i32, by + gy as i32, color, cov);
                }
            });
        }
        cursor_x += scaled.h_advance(gid);
        prev = Some((font_id, gid));
    }
    cursor_x - x
}

#[inline]
fn rounded_rect_sdf(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hw - r);
    let qy = (py - cy).abs() - (hh - r);
    let out_d = (qx.max(0.0).hypot(qy.max(0.0))) - r;
    let in_d = qx.max(qy).min(0.0);
    out_d + in_d
}

fn fill_rounded_rect(
    img: &mut RgbaImage,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    color: [u8; 3],
    alpha: f32,
) {
    let hw = w * 0.5;
    let hh = h * 0.5;
    let cx = x + hw;
    let cy = y + hh;
    let r = radius.min(hw).min(hh);
    let x0 = (x - 2.0).floor().max(0.0) as i32;
    let y0 = (y - 2.0).floor().max(0.0) as i32;
    let x1 = (x + w + 2.0).ceil().min(img.width() as f32) as i32;
    let y1 = (y + h + 2.0).ceil().min(img.height() as f32) as i32;
    for py in y0..y1 {
        for px in x0..x1 {
            let d = rounded_rect_sdf(px as f32 + 0.5, py as f32 + 0.5, cx, cy, hw, hh, r);
            if d < 0.75 {
                let cov = (0.5 - d).clamp(0.0, 1.0);
                blend_pixel(img, px, py, color, cov * alpha);
            }
        }
    }
}

fn stroke_rounded_rect(
    img: &mut RgbaImage,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    stroke_w: f32,
    color: [u8; 3],
    alpha: f32,
) {
    let hw = w * 0.5;
    let hh = h * 0.5;
    let cx = x + hw;
    let cy = y + hh;
    let r = radius.min(hw).min(hh);
    let half_s = stroke_w * 0.5;
    let pad = stroke_w + 2.0;
    let x0 = (x - pad).floor().max(0.0) as i32;
    let y0 = (y - pad).floor().max(0.0) as i32;
    let x1 = (x + w + pad).ceil().min(img.width() as f32) as i32;
    let y1 = (y + h + pad).ceil().min(img.height() as f32) as i32;
    for py in y0..y1 {
        for px in x0..x1 {
            let d = rounded_rect_sdf(px as f32 + 0.5, py as f32 + 0.5, cx, cy, hw, hh, r);
            let ring_d = d.abs() - half_s;
            if ring_d < 0.75 {
                let cov = (0.5 - ring_d).clamp(0.0, 1.0);
                blend_pixel(img, px, py, color, cov * alpha);
            }
        }
    }
}

fn draw_horizontal_divider(img: &mut RgbaImage, x0: i32, x1: i32, y: i32, color: [u8; 3]) {
    let len = (x1 - x0).max(1) as f32;
    for x in x0..=x1 {
        let t = (x - x0) as f32 / len;
        // Subtle fade at the outer 8% edges
        let edge = (t / 0.08).min(1.0).min(((1.0 - t) / 0.08).min(1.0));
        blend_pixel(img, x, y, color, 0.85 * edge);
    }
}

#[inline]
fn dist_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let wx = px - ax;
    let wy = py - ay;
    let len_sq = vx * vx + vy * vy;
    let t = if len_sq > 0.0 {
        ((wx * vx + wy * vy) / len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (px - (ax + t * vx)).hypot(py - (ay + t * vy))
}

/// Renders the exact Docs "D" logo from `web/public/docs-mark.svg`:
/// `viewBox="0 0 64 64"`, `M22 10 V54 M22 10 H34 A22 22 0 0 1 34 54 H22`, `stroke-width="8"`.
fn draw_docs_mark(img: &mut RgbaImage, x: f32, y: f32, size: f32, color: [u8; 3]) {
    let scale = size / 64.0;
    let half_stroke = 4.0 * scale;
    let x0 = (x - 2.0).floor().max(0.0) as i32;
    let y0 = (y - 2.0).floor().max(0.0) as i32;
    let x1 = (x + size + 2.0).ceil().min(img.width() as f32) as i32;
    let y1 = (y + size + 2.0).ceil().min(img.height() as f32) as i32;

    for py in y0..y1 {
        for px in x0..x1 {
            // Map pixel center to 64x64 viewBox coordinates
            let u = (px as f32 + 0.5 - x) / scale;
            let v = (py as f32 + 0.5 - y) / scale;
            let d_stem = dist_segment(u, v, 22.0, 10.0, 22.0, 54.0);
            let d_top = dist_segment(u, v, 22.0, 10.0, 34.0, 10.0);
            let d_bot = dist_segment(u, v, 22.0, 54.0, 34.0, 54.0);
            let d_arc = if u >= 34.0 {
                ((u - 34.0).hypot(v - 32.0) - 22.0).abs()
            } else {
                (u - 34.0).hypot(v - 10.0).min((u - 34.0).hypot(v - 54.0))
            };
            let d_px = d_stem.min(d_top).min(d_bot).min(d_arc) * scale - half_stroke;
            if d_px < 0.75 {
                let cov = (0.5 - d_px).clamp(0.0, 1.0);
                blend_pixel(img, px, py, color, cov);
            }
        }
    }
}

fn draw_circular_avatar(
    img: &mut RgbaImage,
    x: f32,
    y: f32,
    diameter: u32,
    avatar_bytes: Option<&[u8]>,
    author_name: &str,
    fonts: &FontPair,
) {
    let r = diameter as f32 * 0.5;
    let cx = x + r;
    let cy = y + r;

    let decoded: Option<RgbaImage> = avatar_bytes
        .and_then(|bytes| image::load_from_memory(bytes).ok())
        .map(|dyn_img: DynamicImage| {
            let rgba = dyn_img.to_rgba8();
            let (w, h) = rgba.dimensions();
            let side = w.min(h);
            let crop_x = (w - side) / 2;
            let crop_y = (h - side) / 2;
            let cropped = imageops::crop_imm(&rgba, crop_x, crop_y, side, side).to_image();
            imageops::resize(&cropped, diameter, diameter, imageops::FilterType::Lanczos3)
        });

    if let Some(avatar) = decoded {
        // Dark backdrop inside circle for transparent PNG/WebP avatars
        fill_rounded_rect(img, x, y, diameter as f32, diameter as f32, r, [24, 24, 32], 1.0);
        let ix0 = x.floor() as i32;
        let iy0 = y.floor() as i32;
        for dy in 0..diameter {
            for dx in 0..diameter {
                let px = ix0 + dx as i32;
                let py = iy0 + dy as i32;
                let dist = ((px as f32 + 0.5) - cx).hypot((py as f32 + 0.5) - cy);
                let circle_alpha = (r - dist + 0.5).clamp(0.0, 1.0);
                if circle_alpha <= 0.001 {
                    continue;
                }
                let sp = avatar.get_pixel(dx, dy);
                let pixel_alpha = (sp[3] as f32 / 255.0) * circle_alpha;
                blend_pixel(img, px, py, [sp[0], sp[1], sp[2]], pixel_alpha);
            }
        }
    } else {
        // Crisp monogram avatar fallback
        fill_rounded_rect(img, x, y, diameter as f32, diameter as f32, r, [28, 28, 37], 1.0);
        let initial = author_name
            .trim()
            .chars()
            .next()
            .map(|c| c.to_uppercase().collect::<String>())
            .unwrap_or_else(|| "D".to_owned());
        let font_size = diameter as f32 * 0.44;
        let tw = measure_text(&fonts.bold, &fonts.regular, font_size, &initial);
        let tx = cx - tw * 0.5;
        let ty = cy - font_size * 0.56;
        draw_text(img, &fonts.bold, &fonts.regular, font_size, tx, ty, [240, 240, 246], &initial);
    }

    // Crisp subtle ring around avatar
    stroke_rounded_rect(img, x, y, diameter as f32, diameter as f32, r, 1.8, [64, 64, 78], 0.9);
}

fn create_card_canvas() -> RgbaImage {
    let mut img = RgbaImage::from_pixel(OG_WIDTH, OG_HEIGHT, Rgba([9, 9, 11, 255]));

    // Subtle radial ambient glow top-left + secondary bottom-right
    for y in 0..OG_HEIGHT {
        let yf = y as f32;
        for x in 0..OG_WIDTH {
            let xf = x as f32;
            let d1 = ((xf - 210.0).powi(2) + (yf - 110.0).powi(2)).sqrt();
            let g1 = (1.0 - (d1 / 560.0)).max(0.0).powi(2) * 0.055;
            let d2 = ((xf - 1040.0).powi(2) + (yf - 520.0).powi(2)).sqrt();
            let g2 = (1.0 - (d2 / 460.0)).max(0.0).powi(2) * 0.032;
            let glow = g1 + g2;
            if glow > 0.002 {
                blend_pixel(&mut img, x as i32, y as i32, [255, 255, 255], glow);
            }
        }
    }

    // Subtle architectural 48px grid matching Docs' signature style
    let grid_color = [26, 26, 33];
    for x in (0..OG_WIDTH as i32).step_by(48) {
        for y in 0..OG_HEIGHT as i32 {
            blend_pixel(&mut img, x, y, grid_color, 0.45);
        }
    }
    for y in (0..OG_HEIGHT as i32).step_by(48) {
        for x in 0..OG_WIDTH as i32 {
            blend_pixel(&mut img, x, y, grid_color, 0.45);
        }
    }

    // Main framed editorial surface (28px inset)
    fill_rounded_rect(&mut img, 28.0, 24.0, 1144.0, 582.0, 24.0, [13, 13, 17], 0.80);
    stroke_rounded_rect(&mut img, 28.0, 24.0, 1144.0, 582.0, 24.0, 1.2, [42, 42, 54], 0.95);

    img
}

fn draw_brand_corner(img: &mut RgbaImage, right_x: f32, center_y: f32, fonts: &FontPair) {
    let word = "Docs";
    let word_size = 28.0;
    let word_w = measure_text(&fonts.bold, &fonts.regular, word_size, word);
    let mark_size = 34.0;
    let gap = 10.0;
    let start_x = right_x - word_w - gap - mark_size;
    draw_docs_mark(img, start_x, center_y - mark_size * 0.5, mark_size, [250, 250, 252]);
    draw_text(
        img,
        &fonts.bold,
        &fonts.regular,
        word_size,
        start_x + mark_size + gap,
        center_y - word_size * 0.56,
        [250, 250, 252],
        word,
    );
}

fn draw_tags_row(img: &mut RgbaImage, x_start: f32, y: f32, max_x: f32, tags: &[String], fonts: &FontPair) {
    let mut cx = x_start;
    let pill_h = 36.0;
    let font_size = 18.0;
    let pad_x = 16.0;
    let gap = 10.0;

    let mut drawn = 0usize;
    for raw in tags {
        if drawn >= 5 {
            break;
        }
        let cleaned = normalize_whitespace(raw);
        if cleaned.is_empty() {
            continue;
        }
        let label = truncate_line_to_fit(&fonts.regular, &fonts.bold, font_size, &cleaned, 220.0);
        let tw = measure_text(&fonts.regular, &fonts.bold, font_size, &label);
        let pill_w = tw + pad_x * 2.0;
        if cx + pill_w > max_x {
            break;
        }
        fill_rounded_rect(img, cx, y, pill_w, pill_h, pill_h * 0.5, [23, 23, 31], 0.95);
        stroke_rounded_rect(img, cx, y, pill_w, pill_h, pill_h * 0.5, 1.0, [48, 48, 62], 0.95);
        draw_text(
            img,
            &fonts.regular,
            &fonts.bold,
            font_size,
            cx + pad_x,
            y + 8.2,
            [216, 216, 228],
            &label,
        );
        cx += pill_w + gap;
        drawn += 1;
    }
}

fn draw_bottom_right_footer(img: &mut RgbaImage, site_host: &str, fonts: &FontPair) {
    let right_x = 1128.0;
    let y = 550.0;
    let size = 17.0;
    let left_part = site_host;
    let mid_part = "  ·  ";
    let right_part = "No Trade No Life";
    let w1 = measure_text(&fonts.regular, &fonts.bold, size, left_part);
    let w2 = measure_text(&fonts.regular, &fonts.bold, size, mid_part);
    let w3 = measure_text(&fonts.regular, &fonts.bold, size, right_part);
    let mut x = right_x - (w1 + w2 + w3);
    x += draw_text(img, &fonts.regular, &fonts.bold, size, x, y, [132, 132, 148], left_part);
    x += draw_text(img, &fonts.regular, &fonts.bold, size, x, y, [78, 78, 92], mid_part);
    draw_text(img, &fonts.regular, &fonts.bold, size, x, y, [104, 104, 118], right_part);
}

fn encode_png(img: &RgbaImage) -> std::result::Result<Vec<u8>, String> {
    let mut out = Cursor::new(Vec::with_capacity(96 * 1024));
    DynamicImage::ImageRgba8(img.clone())
        .write_to(&mut out, ImageFormat::Png)
        .map_err(|e| format!("png encode failed: {e}"))?;
    Ok(out.into_inner())
}

pub fn render_article_card_png(input: &ArticleCardInput<'_>, fonts: &FontPair) -> std::result::Result<Vec<u8>, String> {
    let mut img = create_card_canvas();

    // 1. Top Header: Author avatar + Name + Date + Intro on left, Docs mark on right
    let avatar_x = 72.0;
    let avatar_y = 58.0;
    let avatar_size = 64u32;
    draw_circular_avatar(
        &mut img,
        avatar_x,
        avatar_y,
        avatar_size,
        input.avatar_bytes,
        input.author_name,
        fonts,
    );

    let author_x = 154.0;
    let author_name = if input.author_name.trim().is_empty() {
        "NTNL Author"
    } else {
        input.author_name.trim()
    };
    let name_max_w = 560.0;
    let display_author = truncate_line_to_fit(&fonts.bold, &fonts.regular, 25.0, author_name, name_max_w);
    let name_w = draw_text(
        &mut img,
        &fonts.bold,
        &fonts.regular,
        25.0,
        author_x,
        61.0,
        [248, 248, 252],
        &display_author,
    );

    if !input.date.trim().is_empty() {
        let sep_w = draw_text(
            &mut img,
            &fonts.regular,
            &fonts.bold,
            20.0,
            author_x + name_w + 10.0,
            66.5,
            [92, 92, 108],
            "·",
        );
        draw_text(
            &mut img,
            &fonts.regular,
            &fonts.bold,
            20.0,
            author_x + name_w + 10.0 + sep_w + 10.0,
            66.5,
            [144, 144, 160],
            input.date.trim(),
        );
    }

    let fallback_intro = if input.lang.to_ascii_lowercase().starts_with("zh") {
        "发布于 Docs"
    } else {
        "Published on Docs"
    };
    let raw_intro = if input.author_intro.trim().is_empty() {
        fallback_intro
    } else {
        input.author_intro.trim()
    };
    let display_intro = truncate_line_to_fit(&fonts.regular, &fonts.bold, 19.0, raw_intro, 740.0);
    draw_text(
        &mut img,
        &fonts.regular,
        &fonts.bold,
        19.0,
        author_x,
        96.0,
        [146, 146, 162],
        &display_intro,
    );

    draw_brand_corner(&mut img, 1128.0, 90.0, fonts);
    draw_horizontal_divider(&mut img, 72, 1128, 144, [38, 38, 49]);

    // 2. Hero Title (adaptive 48px -> 42px to fit cleanly in 1-2 lines)
    let content_x = 72.0;
    let content_w = 1056.0;
    let (title_scale, title_line_h, title_lines) = {
        let (lines_52, ov_52) = wrap_text(&fonts.bold, &fonts.regular, 52.0, input.title, content_w, 1);
        if !ov_52 && lines_52.len() == 1 {
            (52.0, 66.0, lines_52)
        } else {
            let (lines_46, ov_46) = wrap_text(&fonts.bold, &fonts.regular, 46.0, input.title, content_w, 2);
            if !ov_46 {
                (46.0, 60.0, lines_46)
            } else {
                let (lines_40, _) = wrap_text(&fonts.bold, &fonts.regular, 40.0, input.title, content_w, 2);
                (40.0, 53.0, lines_40)
            }
        }
    };

    let mut y = 172.0;
    for line in &title_lines {
        draw_text(
            &mut img,
            &fonts.bold,
            &fonts.regular,
            title_scale,
            content_x,
            y,
            [255, 255, 255],
            line,
        );
        y += title_line_h;
    }

    // 3. Summary / Abstract (3 lines when title is 2 lines, up to 4 lines when title is 1 line)
    let max_summary_lines = if title_lines.len() <= 1 { 4 } else { 3 };
    let summary_scale = 24.5;
    let summary_line_h = 39.0;
    let (summary_lines, _) = wrap_text(
        &fonts.regular,
        &fonts.bold,
        summary_scale,
        input.summary,
        content_w,
        max_summary_lines,
    );

    y += 18.0;
    for line in &summary_lines {
        draw_text(
            &mut img,
            &fonts.regular,
            &fonts.bold,
            summary_scale,
            content_x,
            y,
            [184, 184, 198],
            line,
        );
        y += summary_line_h;
    }

    // 4. Tags row (above bottom safe zone so X's bottom-left overlay never covers tags!)
    if !input.tags.is_empty() {
        let tags_y = (y + 26.0).clamp(404.0, 468.0);
        draw_tags_row(&mut img, content_x, tags_y, 1128.0, input.tags, fonts);
    }

    // 5. Subtle bottom-right footer (keeps bottom-left clean for X's title pill)
    draw_bottom_right_footer(&mut img, input.site_host, fonts);

    encode_png(&img)
}

pub fn render_author_card_png(input: &AuthorCardInput<'_>, fonts: &FontPair) -> std::result::Result<Vec<u8>, String> {
    let mut img = create_card_canvas();

    // Top-right Docs mark
    draw_brand_corner(&mut img, 1128.0, 84.0, fonts);

    // Large circular author avatar + Name + Intro
    draw_circular_avatar(&mut img, 72.0, 82.0, 104, input.avatar_bytes, input.author_name, fonts);

    let name_x = 200.0;
    let name = truncate_line_to_fit(&fonts.bold, &fonts.regular, 46.0, input.author_name, 700.0);
    draw_text(&mut img, &fonts.bold, &fonts.regular, 46.0, name_x, 86.0, [255, 255, 255], &name);

    let intro = if !input.author_intro.trim().is_empty() {
        input.author_intro.trim()
    } else if input.lang.to_ascii_lowercase().starts_with("zh") {
        "Docs 专栏作者"
    } else {
        "Author on Docs"
    };
    let (intro_lines, _) = wrap_text(&fonts.regular, &fonts.bold, 22.0, intro, 880.0, 2);
    let mut iy = 148.0;
    for line in &intro_lines {
        draw_text(&mut img, &fonts.regular, &fonts.bold, 22.0, name_x, iy, [160, 160, 176], line);
        iy += 31.0;
    }

    draw_horizontal_divider(&mut img, 72, 1128, 226, [38, 38, 49]);

    // Bio / profile summary
    let bio_text = if !input.bio.trim().is_empty() {
        input.bio.trim()
    } else {
        intro
    };
    let (bio_lines, _) = wrap_text(&fonts.regular, &fonts.bold, 26.0, bio_text, 1056.0, 4);
    let mut by = 256.0;
    for line in &bio_lines {
        draw_text(&mut img, &fonts.regular, &fonts.bold, 26.0, 72.0, by, [196, 196, 208], line);
        by += 41.0;
    }

    // Count pill + top tags
    let mut pills = Vec::with_capacity(input.tags.len() + 1);
    let count_pill = if input.lang.to_ascii_lowercase().starts_with("zh") {
        format!("{} 篇公开文章", input.article_count)
    } else {
        format!("{} Public Articles", input.article_count)
    };
    pills.push(count_pill);
    for t in input.tags.iter().take(4) {
        pills.push(t.clone());
    }
    let tags_y = (by + 28.0).clamp(388.0, 464.0);
    draw_tags_row(&mut img, 72.0, tags_y, 1128.0, &pills, fonts);

    draw_bottom_right_footer(&mut img, input.site_host, fonts);

    encode_png(&img)
}

fn parse_google_font_urls(css: &str) -> Vec<String> {
    let mut urls = Vec::new();
    let mut rest = css;
    while let Some(idx) = rest.find("url(") {
        let after = &rest[idx + 4..];
        let Some(end) = after.find(')') else { break };
        let raw = after[..end].trim().trim_matches(|c| c == '"' || c == '\'');
        if raw.starts_with("https://fonts.gstatic.com/") {
            urls.push(raw.to_owned());
        }
        rest = &after[end + 1..];
    }
    urls
}

async fn fetch_subset_fonts(lang: &str, unique_chars: &str) -> std::result::Result<FontPair, String> {
    let family = if lang.to_ascii_lowercase().starts_with("ja") {
        "Noto+Sans+JP"
    } else {
        "Noto+Sans+SC"
    };
    let css_url = format!(
        "https://fonts.googleapis.com/css2?family={family}:wght@400;700&text={}",
        percent_encode_query(unique_chars)
    );
    let headers = Headers::new();
    let _ = headers.set("user-agent", "Mozilla/5.0");
    let mut init = RequestInit::new();
    init.with_method(Method::Get).with_headers(headers);
    let req = Request::new_with_init(&css_url, &init).map_err(|e| format!("font css req: {e}"))?;
    let mut css_resp = Fetch::Request(req)
        .send()
        .await
        .map_err(|e| format!("font css fetch: {e}"))?;
    if css_resp.status_code() != 200 {
        return Err(format!("font css status {}", css_resp.status_code()));
    }
    let css = css_resp.text().await.map_err(|e| format!("font css text: {e}"))?;
    let urls = parse_google_font_urls(&css);
    let regular_url = urls.first().ok_or_else(|| "no font url in css".to_owned())?;
    let bold_url = urls.get(1).unwrap_or(regular_url);

    let regular_bytes = fetch_binary(regular_url, 2 * 1024 * 1024).await?;
    let bold_bytes = if bold_url == regular_url {
        regular_bytes.clone()
    } else {
        fetch_binary(bold_url, 2 * 1024 * 1024)
            .await
            .unwrap_or_else(|_| regular_bytes.clone())
    };
    FontPair::from_bytes(regular_bytes, bold_bytes)
}

async fn fetch_binary(url: &str, max_bytes: usize) -> std::result::Result<Vec<u8>, String> {
    let parsed: Url = url.parse().map_err(|_| "invalid binary url".to_owned())?;
    let mut resp = Fetch::Url(parsed)
        .send()
        .await
        .map_err(|e| format!("fetch binary: {e}"))?;
    if resp.status_code() != 200 {
        return Err(format!("binary fetch status {}", resp.status_code()));
    }
    let bytes = resp.bytes().await.map_err(|e| format!("read binary: {e}"))?;
    if bytes.is_empty() || bytes.len() > max_bytes {
        return Err(format!("binary size out of bounds: {}", bytes.len()));
    }
    Ok(bytes)
}

async fn fetch_linkit_profile(owner_id: &str) -> Option<LinkitProfile> {
    let now = crate::db::now();
    let cached = LINKIT_PROFILE_CACHE.with(|cell| {
        let map = cell.borrow();
        map.get(owner_id).and_then(|entry| {
            if now.saturating_sub(entry.fetched_at) < LINKIT_PROFILE_TTL_SECONDS {
                Some(entry.profile.clone())
            } else {
                None
            }
        })
    });
    if let Some(hit) = cached {
        return hit;
    }

    let url = format!("{LINKIT_BASE_URL}/api/public/profiles/{}", percent_encode_query(owner_id));
    let profile = match url.parse::<Url>() {
        Ok(parsed) => match Fetch::Url(parsed).send().await {
            Ok(mut resp) if resp.status_code() == 200 => resp.json::<LinkitProfile>().await.ok(),
            _ => None,
        },
        Err(_) => None,
    };

    LINKIT_PROFILE_CACHE.with(|cell| {
        let mut map = cell.borrow_mut();
        if map.len() > 256 {
            map.clear();
        }
        map.insert(
            owner_id.to_owned(),
            CachedProfile {
                fetched_at: crate::db::now(),
                profile: profile.clone(),
            },
        );
    });
    profile
}

fn png_response(bytes: Vec<u8>, cache_control: &str, head_only: bool) -> Result<Response> {
    let len = bytes.len();
    let mut resp = if head_only {
        Response::empty()?
    } else {
        Response::from_bytes(bytes)?
    };
    resp.headers_mut().set("content-type", "image/png")?;
    resp.headers_mut().set("content-length", &len.to_string())?;
    resp.headers_mut().set("cache-control", cache_control)?;
    resp.headers_mut().set("x-content-type-options", "nosniff")?;
    Ok(resp)
}

fn site_host_from_ctx(ctx: &SiteContext) -> String {
    ctx.canonical_origin
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_owned()
}

pub async fn serve_article_og(
    env: &Env,
    ctx: &SiteContext,
    doc_id: &str,
    lang: Option<&str>,
    head_only: bool,
) -> Result<Response> {
    let db = Db::new(env)?;
    let doc = match db.read_document(doc_id, lang, None).await? {
        Some(Ok(doc)) => doc,
        _ => return Response::error("Not Found", 404),
    };

    let effective_lang = if doc.language.trim().is_empty() || doc.language.eq_ignore_ascii_case("und") {
        "zh-CN"
    } else {
        doc.language.as_str()
    };
    let summary = pick_article_summary(&doc.metadata, &doc.content);
    let date = pick_article_date(&doc.metadata, doc.published_at);
    let linkit = fetch_linkit_profile(&doc.owner_id).await;
    let fallback_name = db
        .author_display_name(&doc.owner_id)
        .await
        .unwrap_or_else(|_| seo::extract_author_display_name(None, None, &doc.owner_id));
    let author_name = linkit
        .as_ref()
        .map(|p| p.username.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or(fallback_name);
    let author_intro = linkit.as_ref().map(|p| p.intro.trim().to_owned()).unwrap_or_default();
    let avatar_url = linkit
        .as_ref()
        .map(|p| p.avatar_url.trim().to_owned())
        .filter(|s| s.starts_with("https://") || s.starts_with("http://"));

    let tags_joined = doc.metadata.tags.join(",");
    let cache_hash = short_sha256_hex(&[
        OG_RENDERER_VERSION,
        &doc.id,
        effective_lang,
        &doc.title,
        &summary,
        &tags_joined,
        &date,
        &author_name,
        &author_intro,
        avatar_url.as_deref().unwrap_or(""),
    ]);
    let r2_key = format!("og/{OG_RENDERER_VERSION}/p/{}/{cache_hash}.png", doc.id);
    let cache_control = "public, max-age=3600, s-maxage=86400, stale-while-revalidate=604800";

    if let Ok(bucket) = env.bucket("MEDIA") {
        if let Ok(Some(obj)) = bucket.get(&r2_key).execute().await {
            if let Some(body) = obj.body() {
                if let Ok(bytes) = body.bytes().await {
                    if !bytes.is_empty() {
                        return png_response(bytes, cache_control, head_only);
                    }
                }
            }
        }
    }

    let site_host = site_host_from_ctx(ctx);
    let mut text_parts: Vec<&str> = vec![
        &doc.title,
        &summary,
        &date,
        &author_name,
        &author_intro,
        &site_host,
        "No Trade No Life",
        "Published on Docs",
        "发布于 Docs",
    ];
    for t in &doc.metadata.tags {
        text_parts.push(t.as_str());
    }
    let unique_chars = collect_unique_chars(&text_parts);

    let Ok(fonts) = fetch_subset_fonts(effective_lang, &unique_chars).await else {
        return Response::redirect(ctx.default_og_image().parse()?);
    };
    let avatar_bytes = match &avatar_url {
        Some(url) => fetch_binary(url, MAX_AVATAR_BYTES).await.ok(),
        None => None,
    };

    let input = ArticleCardInput {
        title: &doc.title,
        summary: &summary,
        tags: &doc.metadata.tags,
        date: &date,
        author_name: &author_name,
        author_intro: &author_intro,
        lang: effective_lang,
        site_host: &site_host,
        avatar_bytes: avatar_bytes.as_deref(),
    };
    let Ok(png) = render_article_card_png(&input, &fonts) else {
        return Response::redirect(ctx.default_og_image().parse()?);
    };

    if let Ok(bucket) = env.bucket("MEDIA") {
        let mut meta = HttpMetadata::default();
        meta.content_type = Some("image/png".to_owned());
        meta.cache_control = Some(cache_control.to_owned());
        let _ = bucket.put(&r2_key, png.clone()).http_metadata(meta).execute().await;
    }

    png_response(png, cache_control, head_only)
}

pub async fn serve_author_og(
    env: &Env,
    ctx: &SiteContext,
    owner_id: &str,
    lang: Option<&str>,
    head_only: bool,
) -> Result<Response> {
    let db = Db::new(env)?;
    let profile = db.public_user_profile(owner_id, lang).await?;
    let docs = db.public_documents_by_owner(owner_id, lang).await?;
    if profile.profile.is_none() && docs.is_empty() {
        return Response::error("Not Found", 404);
    }

    let effective_lang = profile
        .profile
        .as_ref()
        .map(|p| p.language.as_str())
        .filter(|l| !l.trim().is_empty() && !l.eq_ignore_ascii_case("und"))
        .unwrap_or("zh-CN");
    let linkit = fetch_linkit_profile(owner_id).await;
    let fallback_name = seo::extract_author_display_name(
        profile.profile.as_ref().map(|p| p.title.as_str()),
        profile.profile.as_ref().map(|p| p.content.as_str()),
        owner_id,
    );
    let author_name = linkit
        .as_ref()
        .map(|p| p.username.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or(fallback_name);
    let author_intro = linkit.as_ref().map(|p| p.intro.trim().to_owned()).unwrap_or_default();
    let avatar_url = linkit
        .as_ref()
        .map(|p| p.avatar_url.trim().to_owned())
        .filter(|s| s.starts_with("https://") || s.starts_with("http://"));
    let bio = profile
        .profile
        .as_ref()
        .map(|p| pick_article_summary(&p.metadata, &p.content))
        .unwrap_or_default();

    // Collect up to 4 most frequent tags from public articles
    let mut tag_counts: HashMap<String, usize> = HashMap::new();
    for d in &docs {
        for t in &d.metadata.tags {
            let clean = t.trim();
            if !clean.is_empty() {
                *tag_counts.entry(clean.to_owned()).or_insert(0) += 1;
            }
        }
    }
    let mut top_tags: Vec<(String, usize)> = tag_counts.into_iter().collect();
    top_tags.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let tags: Vec<String> = top_tags.into_iter().take(4).map(|(t, _)| t).collect();

    let count_str = docs.len().to_string();
    let tags_joined = tags.join(",");
    let cache_hash = short_sha256_hex(&[
        OG_RENDERER_VERSION,
        owner_id,
        effective_lang,
        &author_name,
        &author_intro,
        &bio,
        &count_str,
        &tags_joined,
        avatar_url.as_deref().unwrap_or(""),
    ]);
    let r2_key = format!("og/{OG_RENDERER_VERSION}/u/{owner_id}/{cache_hash}.png");
    let cache_control = "public, max-age=3600, s-maxage=86400, stale-while-revalidate=604800";

    if let Ok(bucket) = env.bucket("MEDIA") {
        if let Ok(Some(obj)) = bucket.get(&r2_key).execute().await {
            if let Some(body) = obj.body() {
                if let Ok(bytes) = body.bytes().await {
                    if !bytes.is_empty() {
                        return png_response(bytes, cache_control, head_only);
                    }
                }
            }
        }
    }

    let site_host = site_host_from_ctx(ctx);
    let mut text_parts: Vec<&str> = vec![
        &author_name,
        &author_intro,
        &bio,
        &site_host,
        "No Trade No Life",
        "Docs 专栏作者",
        "Author on Docs",
        "Public Articles",
        "篇公开文章",
    ];
    for t in &tags {
        text_parts.push(t.as_str());
    }
    let unique_chars = collect_unique_chars(&text_parts);

    let Ok(fonts) = fetch_subset_fonts(effective_lang, &unique_chars).await else {
        return Response::redirect(ctx.default_og_image().parse()?);
    };
    let avatar_bytes = match &avatar_url {
        Some(url) => fetch_binary(url, MAX_AVATAR_BYTES).await.ok(),
        None => None,
    };

    let input = AuthorCardInput {
        author_name: &author_name,
        author_intro: &author_intro,
        bio: &bio,
        article_count: docs.len(),
        tags: &tags,
        lang: effective_lang,
        site_host: &site_host,
        avatar_bytes: avatar_bytes.as_deref(),
    };
    let Ok(png) = render_author_card_png(&input, &fonts) else {
        return Response::redirect(ctx.default_og_image().parse()?);
    };

    if let Ok(bucket) = env.bucket("MEDIA") {
        let mut meta = HttpMetadata::default();
        meta.content_type = Some("image/png".to_owned());
        meta.cache_control = Some(cache_control.to_owned());
        let _ = bucket.put(&r2_key, png.clone()).http_metadata(meta).execute().await;
    }

    png_response(png, cache_control, head_only)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_google_font_urls() {
        let css = r#"
@font-face {
  font-family: 'Noto Sans SC';
  font-weight: 400;
  src: url(https://fonts.gstatic.com/l/font?kit=abc400) format('truetype');
}
@font-face {
  font-family: 'Noto Sans SC';
  font-weight: 700;
  src: url(https://fonts.gstatic.com/l/font?kit=abc700) format('truetype');
}
"#;
        let urls = parse_google_font_urls(css);
        assert_eq!(urls.len(), 2);
        assert!(urls[0].ends_with("abc400"));
        assert!(urls[1].ends_with("abc700"));
    }

    #[test]
    fn renders_preview_png_when_env_fonts_provided() {
        let Ok(reg_path) = std::env::var("OG_PREVIEW_REG_FONT") else {
            return;
        };
        let bold_path = std::env::var("OG_PREVIEW_BOLD_FONT").unwrap_or_else(|_| reg_path.clone());
        let reg = std::fs::read(&reg_path).expect("read regular font");
        let bold = std::fs::read(&bold_path).expect("read bold font");
        let fonts = FontPair::from_bytes(reg, bold).expect("load fonts");
        let avatar = std::env::var("OG_PREVIEW_AVATAR")
            .ok()
            .and_then(|p| std::fs::read(p).ok());

        let tags = vec![
            "架构优化".to_owned(),
            "网络性能".to_owned(),
            "AWS".to_owned(),
            "OpenAI".to_owned(),
            "工具调用".to_owned(),
        ];
        let article_png = render_article_card_png(
            &ArticleCardInput {
                title: "将每日网络等待从3小时压缩到3分钟",
                summary: "文章通过50万次真实调用数据，定位了跨国推理流量造成的主要等待。将推理部署到AWS US、工具执行保留在中国后，每日网络等待从约3小时降至约3分钟。",
                tags: &tags,
                date: "2026-09-08",
                author_name: "CZ",
                author_intro: "NTNL 创始人。关注量化交易、AI 领域。",
                lang: "zh-CN",
                site_host: "docs.ntnl.io",
                avatar_bytes: avatar.as_deref(),
            },
            &fonts,
        )
        .expect("render article card");
        let out_article = std::env::var("OG_PREVIEW_OUT").unwrap_or_else(|_| "/tmp/og-article-preview.png".to_owned());
        std::fs::write(&out_article, &article_png).expect("write article preview");

        let author_png = render_author_card_png(
            &AuthorCardInput {
                author_name: "CZ",
                author_intro: "NTNL 创始人。关注量化交易、AI 领域。",
                bio: "记录量化交易系统、AI Agent 工程架构、上下文工程与基础设施实战复盘。",
                article_count: 18,
                tags: &tags,
                lang: "zh-CN",
                site_host: "docs.ntnl.io",
                avatar_bytes: avatar.as_deref(),
            },
            &fonts,
        )
        .expect("render author card");
        let out_author =
            std::env::var("OG_PREVIEW_AUTHOR_OUT").unwrap_or_else(|_| "/tmp/og-author-preview.png".to_owned());
        std::fs::write(&out_author, &author_png).expect("write author preview");

        // Also verify dimensions
        let decoded = image::load_from_memory(&article_png).expect("decode article png");
        assert_eq!((decoded.width(), decoded.height()), (OG_WIDTH, OG_HEIGHT));
    }
}
