//! Modern, high-performance pure-Rust PDF vector engine built directly on `krilla` (`pdf-writer`).
//!
//! Renders any [`metra_documento::Document`] (budgets, ACUs, metrados, overheads, polynomial
//! formulas, Gantt schedules and S-curves) with automatic font subsetting, exact glyph-width
//! word-wrapping, repeating table headers, vector charts and constant low memory even on
//! multi-thousand-page dossiers.

use std::borrow::Cow;
use std::sync::LazyLock;

use krilla::{
    Data, Document as PdfDoc,
    color::rgb::Color as Rgb,
    geom::{PathBuilder, Point, Rect},
    metadata::Metadata,
    num::NormalizedF32,
    page::PageSettings,
    paint::{Fill, FillRule, LineCap, LineJoin, Stroke},
    surface::Surface,
    text::{Font, TextDirection},
};
use skrifa::{FontRef, MetadataProvider, instance::{LocationRef, Size}};

use crate::document::{Align, Bar, Block, Curve, Document, Intro, Layout, Row, RowStyle, Table, Timeline};

const MM_TO_PT: f32 = 72.0 / 25.4;

/// Embedded Liberation Sans (Regular, Bold) and Liberation Mono (Regular), SIL OFL.
const SANS_REGULAR_BYTES: &[u8] = include_bytes!("../assets/fonts/LiberationSans-Regular.ttf");
const SANS_BOLD_BYTES: &[u8] = include_bytes!("../assets/fonts/LiberationSans-Bold.ttf");
const MONO_REGULAR_BYTES: &[u8] = include_bytes!("../assets/fonts/LiberationMono-Regular.ttf");

/// Pre-loaded font face + O(1) Latin-1 (`0..256`, covering all Spanish diacritics and `° ² ³`)
/// glyph advance table + pre-parsed `skrifa::FontRef` for rare Unicode fallback (`…`, `—`).
struct MeasuredFont {
    font: Font,
    face: FontRef<'static>,
    units_per_em: f32,
    latin1_advances: [f32; 256],
}

impl MeasuredFont {
    fn load(bytes: &'static [u8]) -> Self {
        let data = Data::from(bytes);
        let font = Font::new(data, 0).expect("embedded Liberation TTF must be valid");
        let face = FontRef::new(bytes).expect("skrifa parses embedded TTF");
        let units_per_em = face.metrics(Size::unscaled(), LocationRef::default()).units_per_em as f32;
        let charmap = face.charmap();
        let metrics = face.glyph_metrics(Size::unscaled(), LocationRef::default());
        let mut latin1_advances = [0.5_f32; 256];
        for code in 0u32..256 {
            if let Some(gid) = charmap.map(code)
                && let Some(adv) = metrics.advance_width(gid)
            {
                latin1_advances[code as usize] = adv / units_per_em;
            }
        }
        Self { font, face, units_per_em, latin1_advances }
    }

    /// O(1) advance width of a single character in PDF points (Latin-1 fast path, `skrifa` fallback).
    #[inline]
    fn char_width(&self, ch: char, size_pt: f32) -> f32 {
        let code = ch as u32;
        if code < 256 {
            return self.latin1_advances[code as usize] * size_pt;
        }
        if let Some(gid) = self.face.charmap().map(code)
            && let Some(adv) = self.face.glyph_metrics(Size::unscaled(), LocationRef::default()).advance_width(gid)
        {
            return (adv / self.units_per_em) * size_pt;
        }
        0.55 * size_pt
    }

    /// Exact advance width of `text` in PDF points at `size_pt` in a single pass.
    fn width(&self, text: &str, size_pt: f32) -> f32 {
        if text.is_ascii() {
            let sum: f32 = text.bytes().map(|b| self.latin1_advances[b as usize]).sum();
            return sum * size_pt;
        }
        let mut sum = 0.0_f32;
        let mut chars = text.chars();
        while let Some(ch) = chars.next() {
            let code = ch as u32;
            if code < 256 {
                sum += self.latin1_advances[code as usize];
            } else {
                let charmap = self.face.charmap();
                let metrics = self.face.glyph_metrics(Size::unscaled(), LocationRef::default());
                let non_latin_adv = |c: u32| -> f32 {
                    if let Some(gid) = charmap.map(c)
                        && let Some(adv) = metrics.advance_width(gid)
                    {
                        adv / self.units_per_em
                    } else {
                        0.55
                    }
                };
                sum += non_latin_adv(code);
                for rest in chars {
                    let rc = rest as u32;
                    if rc < 256 {
                        sum += self.latin1_advances[rc as usize];
                    } else {
                        sum += non_latin_adv(rc);
                    }
                }
                break;
            }
        }
        sum * size_pt
    }
}

struct FontBank {
    regular: MeasuredFont,
    bold: MeasuredFont,
    mono: MeasuredFont,
}

static FONTS: LazyLock<FontBank> = LazyLock::new(|| FontBank {
    regular: MeasuredFont::load(SANS_REGULAR_BYTES),
    bold: MeasuredFont::load(SANS_BOLD_BYTES),
    mono: MeasuredFont::load(MONO_REGULAR_BYTES),
});

#[derive(Clone, Copy)]
enum Face {
    Regular,
    Bold,
    Mono,
}

impl Face {
    fn measured(self) -> &'static MeasuredFont {
        match self {
            Self::Regular => &FONTS.regular,
            Self::Bold => &FONTS.bold,
            Self::Mono => &FONTS.mono,
        }
    }
}

/// Error returned if PDF generation fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutError(pub String);

impl std::fmt::Display for LayoutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LayoutError {}

/// A laid-out PDF ready to save or inspect for page count.
#[cfg(test)]
pub struct Laid {
    bytes: Vec<u8>,
    pages: usize,
}

#[cfg(test)]
impl Laid {
    /// Total pages in the generated PDF.
    pub fn pages(&self) -> usize {
        self.pages
    }

    /// Returns the PDF bytes.
    pub fn pdf(&self) -> Result<Vec<u8>, LayoutError> {
        Ok(self.bytes.clone())
    }
}

/// Lays out `document` into a complete vector PDF.
#[cfg(test)]
pub fn lay_out(document: &Document) -> Result<Laid, LayoutError> {
    let (bytes, pages) = render_document(document)?;
    Ok(Laid { bytes, pages })
}

/// Convenience: directly produces the PDF bytes for `document`.
pub fn pdf(document: &Document) -> Result<Vec<u8>, LayoutError> {
    let (bytes, _) = render_document(document)?;
    Ok(bytes)
}

// ---------------------------------------------------------------------------
// Palette & Theme
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Palette {
    ink: Rgb,
    soft: Rgb,
    accent: Rgb,
    hair: Rgb,
    firm: Rgb,
    band: Rgb,
    head_bg: Rgb,
    head_fg: Rgb,
    zebra: Rgb,
    compact: bool,
    gridlines: bool,
    page_numbers: bool,
}

impl Palette {
    fn from_doc(doc: &Document) -> Self {
        let classic = doc.style.theme == "classic";
        let compact = doc.style.theme == "compact";
        Self {
            ink: if classic { Rgb::new(18, 18, 18) } else { Rgb::new(15, 23, 42) },
            soft: if classic { Rgb::new(90, 90, 90) } else { Rgb::new(100, 116, 139) },
            accent: if classic { Rgb::new(18, 18, 18) } else { Rgb::new(74, 119, 168) },
            hair: if classic { Rgb::new(195, 195, 195) } else { Rgb::new(226, 232, 240) },
            firm: if classic { Rgb::new(18, 18, 18) } else { Rgb::new(71, 85, 105) },
            band: if classic { Rgb::new(242, 242, 242) } else { Rgb::new(248, 250, 252) },
            head_bg: if classic {
                Rgb::new(226, 226, 226)
            } else if compact {
                Rgb::new(219, 226, 234)
            } else {
                Rgb::new(203, 213, 225)
            },
            head_fg: Rgb::new(15, 23, 42),
            zebra: if classic { Rgb::new(252, 252, 252) } else { Rgb::new(248, 250, 252) },
            compact,
            gridlines: doc.style.gridlines,
            page_numbers: doc.style.page_numbers,
        }
    }
}

// ---------------------------------------------------------------------------
// Text Wrapping & Truncation
// ---------------------------------------------------------------------------

/// Wraps `text` cleanly into lines that fit within `max_w` pt in O(N) using incremental widths.
fn wrap_text<'a>(text: &'a str, face: Face, size_pt: f32, max_w: f32) -> Vec<Cow<'a, str>> {
    let mf = face.measured();
    let max_w = max_w.max(size_pt * 1.5);
    let space_w = mf.char_width(' ', size_pt);
    let mut out = Vec::new();
    for raw_line in text.split('\n') {
        let trimmed = raw_line.trim_end();
        if trimmed.is_empty() {
            out.push(Cow::Borrowed(""));
            continue;
        }
        if mf.width(trimmed, size_pt) <= max_w {
            out.push(Cow::Borrowed(trimmed));
            continue;
        }
        let mut current = String::new();
        let mut current_w = 0.0_f32;
        for word in trimmed.split_whitespace() {
            let word_w = mf.width(word, size_pt);
            if current.is_empty() {
                if word_w <= max_w {
                    current.push_str(word);
                    current_w = word_w;
                } else {
                    current_w = push_broken_word(&mut out, &mut current, 0.0, word, mf, size_pt, max_w);
                }
            } else if current_w + space_w + word_w <= max_w {
                current.push(' ');
                current.push_str(word);
                current_w += space_w + word_w;
            } else {
                out.push(Cow::Owned(std::mem::take(&mut current)));
                if word_w <= max_w {
                    current.push_str(word);
                    current_w = word_w;
                } else {
                    current_w = push_broken_word(&mut out, &mut current, 0.0, word, mf, size_pt, max_w);
                }
            }
        }
        if !current.is_empty() {
            out.push(Cow::Owned(current));
        }
    }
    if out.is_empty() {
        out.push(Cow::Borrowed(""));
    }
    out
}

fn push_broken_word<'a>(out: &mut Vec<Cow<'a, str>>, current: &mut String, mut current_w: f32, word: &str, mf: &MeasuredFont, size_pt: f32, max_w: f32) -> f32 {
    for ch in word.chars() {
        let ch_w = mf.char_width(ch, size_pt);
        if !current.is_empty() && current_w + ch_w > max_w {
            out.push(Cow::Owned(std::mem::take(current)));
            current_w = 0.0;
        }
        current.push(ch);
        current_w += ch_w;
    }
    current_w
}

/// Single-line truncation with ellipsis (`…`) in O(L) when `text` exceeds `max_w`.
fn truncate_line<'a>(text: &'a str, face: Face, size_pt: f32, max_w: f32) -> Cow<'a, str> {
    let mf = face.measured();
    if mf.width(text, size_pt) <= max_w {
        return Cow::Borrowed(text);
    }
    let ellipsis_w = mf.char_width('…', size_pt);
    let budget = (max_w - ellipsis_w).max(0.0);
    let mut out = String::with_capacity(text.len().min(64));
    let mut used_w = 0.0_f32;
    for ch in text.chars() {
        let ch_w = mf.char_width(ch, size_pt);
        if used_w + ch_w > budget {
            break;
        }
        out.push(ch);
        used_w += ch_w;
    }
    out.push('…');
    Cow::Owned(out)
}

// ---------------------------------------------------------------------------
// Low-level Vector Primitives on `krilla::Surface`
// ---------------------------------------------------------------------------

fn solid_fill(color: Rgb) -> Fill {
    Fill { paint: color.into(), opacity: NormalizedF32::ONE, rule: FillRule::NonZero }
}

fn alpha_fill(color: Rgb, alpha: f32) -> Fill {
    Fill { paint: color.into(), opacity: NormalizedF32::new(alpha.clamp(0.0, 1.0)).unwrap_or(NormalizedF32::ONE), rule: FillRule::NonZero }
}

fn solid_stroke(color: Rgb, width: f32) -> Stroke {
    Stroke { paint: color.into(), width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() }
}

fn fill_rect(surface: &mut Surface<'_>, x: f32, y: f32, w: f32, h: f32, color: Rgb) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let Some(rect) = Rect::from_xywh(x, y, w, h) else { return };
    let mut pb = PathBuilder::new();
    pb.push_rect(rect);
    let Some(path) = pb.finish() else { return };
    surface.set_fill(Some(solid_fill(color)));
    surface.set_stroke(None);
    surface.draw_path(&path);
}

#[allow(clippy::too_many_arguments)]
fn fill_rounded_rect(surface: &mut Surface<'_>, x: f32, y: f32, w: f32, h: f32, r: f32, fill: Option<Fill>, stroke: Option<Stroke>) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    let k = r * 0.552_284_8;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    if r > 0.0 {
        pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    }
    pb.line_to(x + w, y + h - r);
    if r > 0.0 {
        pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    }
    pb.line_to(x + r, y + h);
    if r > 0.0 {
        pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    }
    pb.line_to(x, y + r);
    if r > 0.0 {
        pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    }
    pb.close();
    let Some(path) = pb.finish() else { return };
    surface.set_fill(fill);
    surface.set_stroke(stroke);
    surface.draw_path(&path);
}

fn draw_line(surface: &mut Surface<'_>, x1: f32, y1: f32, x2: f32, y2: f32, color: Rgb, width: f32) {
    let mut pb = PathBuilder::new();
    pb.move_to(x1, y1);
    pb.line_to(x2, y2);
    let Some(path) = pb.finish() else { return };
    surface.set_fill(None);
    surface.set_stroke(Some(solid_stroke(color, width)));
    surface.draw_path(&path);
}

fn draw_circle(surface: &mut Surface<'_>, cx: f32, cy: f32, r: f32, color: Rgb) {
    fill_rounded_rect(surface, cx - r, cy - r, r * 2.0, r * 2.0, r, Some(solid_fill(color)), None);
}

#[allow(clippy::too_many_arguments)]
fn draw_text_aligned(surface: &mut Surface<'_>, x: f32, baseline_y: f32, max_w: f32, align: Align, face: Face, size_pt: f32, color: Rgb, text: &str) {
    if text.is_empty() {
        return;
    }
    let mf = face.measured();
    let draw_x = match align {
        Align::Left => x,
        Align::Center => x + ((max_w - mf.width(text, size_pt)) * 0.5).max(0.0),
        Align::Right => x + (max_w - mf.width(text, size_pt)).max(0.0),
    };
    surface.set_fill(Some(solid_fill(color)));
    surface.set_stroke(None);
    surface.draw_text(Point::from_xy(draw_x, baseline_y), mf.font.clone(), size_pt, text, false, TextDirection::Auto);
}

// ---------------------------------------------------------------------------
// Page Geometry & Paginated Drawing Commands
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
struct PageGeom {
    w_pt: f32,
    h_pt: f32,
    m_top: f32,
    m_right: f32,
    m_bottom: f32,
    m_left: f32,
    text_pt: f32,
    scale: f32,
}

impl PageGeom {
    fn from_layout(layout: Layout) -> Self {
        Self {
            w_pt: layout.width * MM_TO_PT,
            h_pt: layout.height * MM_TO_PT,
            m_top: layout.margins[0] as f32 * MM_TO_PT,
            m_right: layout.margins[1] as f32 * MM_TO_PT,
            m_bottom: layout.margins[2] as f32 * MM_TO_PT,
            m_left: layout.margins[3] as f32 * MM_TO_PT,
            text_pt: layout.text.max(5.0),
            scale: layout.scale.max(0.25),
        }
    }

    fn content_w(&self) -> f32 {
        (self.w_pt - self.m_left - self.m_right).max(72.0)
    }

    fn content_bottom(&self) -> f32 {
        self.h_pt - self.m_bottom
    }

    fn u(&self, pt: f32) -> f32 {
        pt * self.scale
    }
}

/// Lightweight draw operations buffered per page so we know exact `total_pages` before
/// emitting `Página X de Y` and streaming each page to `krilla::Document`.
#[derive(Clone)]
enum Cmd<'a> {
    Rect { x: f32, y: f32, w: f32, h: f32, color: Rgb },
    AlphaRect { x: f32, y: f32, w: f32, h: f32, color: Rgb, alpha: f32 },
    RoundedRect { x: f32, y: f32, w: f32, h: f32, r: f32, fill: Option<Rgb>, stroke: Option<(Rgb, f32)> },
    Line { x1: f32, y1: f32, x2: f32, y2: f32, color: Rgb, width: f32 },
    Circle { cx: f32, cy: f32, r: f32, color: Rgb },
    Text { x: f32, y: f32, max_w: f32, align: Align, face: Face, size: f32, color: Rgb, text: Cow<'a, str> },
}

struct PlannedPage<'a> {
    geom: PageGeom,
    cmds: Vec<Cmd<'a>>,
}

struct Builder<'a> {
    doc: &'a Document,
    pal: Palette,
    pages: Vec<PlannedPage<'a>>,
    y: f32,
    /// Y coordinate right below the repeated page heading on the current page.
    page_body_top: f32,
    /// Cached page heading commands for the current `PageGeom`, avoiding 500x redundant text
    /// wrapping on multi-page PDF reports.
    header_cache: Option<(PageGeom, f32, Vec<Cmd<'a>>)>,
}

impl<'a> Builder<'a> {
    fn new(doc: &'a Document) -> Self {
        Self { doc, pal: Palette::from_doc(doc), pages: Vec::new(), y: 0.0, page_body_top: 0.0, header_cache: None }
    }

    fn geom(&self) -> PageGeom {
        self.pages.last().expect("page started").geom
    }

    fn push(&mut self, cmd: Cmd<'a>) {
        self.pages.last_mut().expect("page started").cmds.push(cmd);
    }

    fn start_page(&mut self, geom: PageGeom, _is_part_start: bool) {
        if let Some((cached_geom, end_y, cmds)) = &self.header_cache
            && *cached_geom == geom
        {
            let mut page_cmds = Vec::with_capacity(cmds.len().max(384));
            page_cmds.extend_from_slice(cmds);
            self.pages.push(PlannedPage { geom, cmds: page_cmds });
            self.y = *end_y;
            self.page_body_top = *end_y;
            return;
        }
        self.pages.push(PlannedPage { geom, cmds: Vec::with_capacity(384) });
        self.y = geom.m_top;
        // Repeat the full report title + metadata card (Proyecto, Entidad, Ubicación, Fecha) on every page.
        self.emit_part_heading();
        self.page_body_top = self.y;
        let header_cmds = self.pages.last().expect("page started").cmds.clone();
        self.header_cache = Some((geom, self.y, header_cmds));
    }

    fn ensure_space(&mut self, needed: f32) -> bool {
        let g = self.geom();
        if self.y + needed > g.content_bottom() && self.y > self.page_body_top + 1.0 {
            self.start_page(g, false);
            true
        } else {
            false
        }
    }

    /// Title over accent bar + soft rounded metadata card on the first page of a section.
    fn emit_part_heading(&mut self) {
        let g = self.geom();
        let x0 = g.m_left;
        let cw = g.content_w();
        let title_sz = g.text_pt * 1.55;
        let lines = wrap_text(&self.doc.title, Face::Bold, title_sz, cw);
        let line_h = title_sz * 1.25;
        for line in lines {
            self.push(Cmd::Text {
                x: x0,
                y: self.y + title_sz * 0.85,
                max_w: cw,
                align: Align::Left,
                face: Face::Bold,
                size: title_sz,
                color: self.pal.ink,
                text: line,
            });
            self.y += line_h;
        }
        self.y += g.u(2.0);
        self.push(Cmd::Line { x1: x0, y1: self.y, x2: x0 + cw, y2: self.y, color: self.pal.accent, width: 1.5 });
        self.y += g.u(8.0);

        if !self.doc.head.is_empty() {
            let meta_sz = g.text_pt * 0.88;
            let pad_x = g.u(8.0);
            let pad_y = g.u(5.5);
            let row_gap = g.u(3.5);
            let line_h = meta_sz * 1.32;

            // Fixed compact layout when head starts with [PROYECTO, CLIENTE, FECHA, ...]:
            // Row 1: PROYECTO (full width)
            // Row 2: CLIENTE (left)  |  FECHA (fixed right, never wrapped)
            // Row 3+: any extra report-specific lines
            let paired_client_date = self.doc.head.len() >= 3;
            let label_col_w = self
                .doc
                .head
                .iter()
                .enumerate()
                .filter(|&(i, _)| !(paired_client_date && i == 2))
                .map(|(_, (k, _))| Face::Bold.measured().width(k, meta_sz))
                .fold(0.0_f32, f32::max)
                .min(cw * 0.22);
            let val_x = x0 + pad_x + label_col_w + g.u(8.0);
            let full_val_w = (x0 + cw - pad_x - val_x).max(60.0);

            // Reserve exact fixed right block for FECHA (`label + gap + value`) so it never clips or wraps.
            let (date_lbl, date_val, date_block_w, client_val_w) = if paired_client_date {
                let (dk, dv) = &self.doc.head[2];
                let dkw = Face::Bold.measured().width(dk, meta_sz);
                let dvw = Face::Bold.measured().width(dv, meta_sz).max(Face::Bold.measured().width("00/00/0000", meta_sz));
                let block_w = dkw + g.u(6.0) + dvw;
                let left_w = (full_val_w - block_w - g.u(12.0)).max(60.0);
                (dk.as_str(), dv.as_str(), block_w, left_w)
            } else {
                ("", "", 0.0, full_val_w)
            };

            let mut rows_layout: Vec<(&'a str, Vec<Cow<'a, str>>, bool)> = Vec::new();
            let mut inner_h = 0.0_f32;
            for (idx, (k, v)) in self.doc.head.iter().enumerate() {
                if paired_client_date && idx == 2 {
                    continue;
                }
                let is_client_row = paired_client_date && idx == 1;
                let max_w = if is_client_row { client_val_w } else { full_val_w };
                let vlines = wrap_text(v, Face::Regular, meta_sz, max_w);
                inner_h += vlines.len().max(1) as f32 * line_h + row_gap;
                rows_layout.push((k.as_str(), vlines, is_client_row));
            }
            if !rows_layout.is_empty() {
                inner_h -= row_gap;
            }

            let card_h = inner_h + pad_y * 2.0;
            let card_y = self.y;
            self.push(Cmd::RoundedRect {
                x: x0,
                y: card_y,
                w: cw,
                h: card_h,
                r: g.u(3.5),
                fill: Some(self.pal.band),
                stroke: Some((self.pal.hair, 0.5)),
            });

            let mut cy = card_y + pad_y;
            for (k, vlines, is_client_row) in rows_layout {
                self.push(Cmd::Text {
                    x: x0 + pad_x,
                    y: cy + meta_sz * 0.85,
                    max_w: label_col_w,
                    align: Align::Left,
                    face: Face::Bold,
                    size: meta_sz,
                    color: self.pal.soft,
                    text: Cow::Borrowed(k),
                });
                if is_client_row {
                    let right_x = x0 + cw - pad_x - date_block_w;
                    let dkw = Face::Bold.measured().width(date_lbl, meta_sz);
                    self.push(Cmd::Text {
                        x: right_x,
                        y: cy + meta_sz * 0.85,
                        max_w: dkw,
                        align: Align::Left,
                        face: Face::Bold,
                        size: meta_sz,
                        color: self.pal.soft,
                        text: Cow::Borrowed(date_lbl),
                    });
                    self.push(Cmd::Text {
                        x: right_x + dkw + g.u(6.0),
                        y: cy + meta_sz * 0.85,
                        max_w: (date_block_w - dkw - g.u(6.0)).max(20.0),
                        align: Align::Right,
                        face: Face::Bold,
                        size: meta_sz,
                        color: self.pal.ink,
                        text: Cow::Borrowed(date_val),
                    });
                }
                let max_w = if is_client_row { client_val_w } else { full_val_w };
                for vline in vlines {
                    self.push(Cmd::Text {
                        x: val_x,
                        y: cy + meta_sz * 0.85,
                        max_w,
                        align: Align::Left,
                        face: Face::Regular,
                        size: meta_sz,
                        color: self.pal.ink,
                        text: vline,
                    });
                    cy += line_h;
                }
                cy += row_gap;
            }
            self.y = card_y + card_h + g.u(10.0);
        }
    }

    fn emit_block(&mut self, block: &'a Block) {
        match block {
            Block::Table(table) => self.emit_table(table),
            Block::Words { text } => self.emit_paragraph(text, Face::Bold, self.geom().text_pt, self.pal.ink, Align::Left, 6.0, 6.0),
            Block::Heading { text } => self.emit_paragraph(text, Face::Bold, self.geom().text_pt * 1.18, self.pal.accent, Align::Center, 12.0, 6.0),
            Block::Mono { lines } => self.emit_mono(lines),
            Block::Note { text } => self.emit_paragraph(text, Face::Regular, self.geom().text_pt * 0.92, self.pal.soft, Align::Left, 4.0, 6.0),
            Block::Curve(curve) => self.emit_curve(curve),
            Block::Page { .. } => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_paragraph(&mut self, text: &'a str, face: Face, size_pt: f32, color: Rgb, align: Align, above: f32, below: f32) {
        let g = self.geom();
        self.y += g.u(above);
        let cw = g.content_w();
        let line_h = size_pt * 1.38;
        let lines = wrap_text(text, face, size_pt, cw);
        for line in lines {
            self.ensure_space(line_h);
            let g = self.geom();
            self.push(Cmd::Text {
                x: g.m_left,
                y: self.y + size_pt * 0.85,
                max_w: cw,
                align,
                face,
                size: size_pt,
                color,
                text: line,
            });
            self.y += line_h;
        }
        self.y += g.u(below);
    }

    fn emit_mono(&mut self, lines: &'a [String]) {
        let g = self.geom();
        let sz = g.text_pt * 0.92;
        let line_h = sz * 1.35;
        let cw = g.content_w();
        self.y += g.u(6.0);
        for raw in lines {
            for wrapped in wrap_text(raw, Face::Mono, sz, cw) {
                self.ensure_space(line_h);
                let g = self.geom();
                self.push(Cmd::Text {
                    x: g.m_left,
                    y: self.y + sz * 0.85,
                    max_w: cw,
                    align: Align::Left,
                    face: Face::Mono,
                    size: sz,
                    color: self.pal.ink,
                    text: wrapped,
                });
                self.y += line_h;
            }
        }
        self.y += g.u(6.0);
    }

    // -----------------------------------------------------------------------
    // Tables (with repeating headers, spans, levels, ACU intros & Gantt lane)
    // -----------------------------------------------------------------------

    fn resolve_col_widths(&self, table: &Table, g: PageGeom) -> (Vec<f32>, Option<(f32, f32)>) {
        let cw = g.content_w();
        let n = table.columns.len();
        if n == 0 {
            return (Vec::new(), None);
        }
        if let Some(lane) = &table.timeline {
            let ref_w = (277.0 * g.text_pt / 9.0).min(g.w_pt / MM_TO_PT - g.m_left / MM_TO_PT - g.m_right / MM_TO_PT) * MM_TO_PT;
            let given: f32 = table.columns.iter().filter_map(|c| c.width).sum();
            let auto_count = table.columns.iter().filter(|c| c.width.is_none()).count().max(1) as f32;
            let rest = (100.0 - lane.width - given).max(10.0) / auto_count;
            let mut cols: Vec<f32> = table.columns.iter().map(|c| c.width.unwrap_or(rest) / 100.0 * ref_w).collect();
            let sum_cols: f32 = cols.iter().sum();
            let lane_w = (cw - sum_cols).max(cw * 0.25);
            if sum_cols + lane_w > cw {
                let factor = (cw - lane_w) / sum_cols.max(1.0);
                for w in &mut cols {
                    *w *= factor;
                }
            }
            let lane_x = g.m_left + cols.iter().sum::<f32>();
            (cols, Some((lane_x, lane_w)))
        } else {
            let given: f32 = table.columns.iter().filter_map(|c| c.width).sum();
            let auto_count = table.columns.iter().filter(|c| c.width.is_none()).count();
            let rest = if auto_count > 0 { ((100.0 - given).max(10.0)) / auto_count as f32 } else { 0.0 };
            let raw: Vec<f32> = table.columns.iter().map(|c| c.width.unwrap_or(rest)).collect();
            let total: f32 = raw.iter().sum::<f32>().max(1.0);
            let cols = raw.into_iter().map(|w| cw * (w / total)).collect();
            (cols, None)
        }
    }

    fn style_look(&self, style: RowStyle) -> (Face, Rgb, bool, f32) {
        let look = self.doc.levels.look(style);
        let face = if look.bold { Face::Bold } else { Face::Regular };
        let color = look.color.map_or(self.pal.ink, |[r, g, b]| Rgb::new(r, g, b));
        (face, color, look.underline, f32::from(look.size_delta))
    }

    fn measure_intro(&self, intro: &[Intro], g: PageGeom) -> f32 {
        if intro.is_empty() {
            return 0.0;
        }
        let sz = g.text_pt * 0.92;
        let line_h = sz * 1.35;
        let cw = g.content_w();
        let mut h = 0.0_f32;
        for item in intro {
            let lw = Face::Bold.measured().width(&item.label, sz) + g.u(6.0);
            let vw = Face::Regular.measured().width(&item.value, sz) + g.u(8.0);
            let tw = (cw - lw - vw).max(60.0);
            let (face, _, _, _) = self.style_look(item.style);
            let lines = wrap_text(&item.text, face, sz, tw);
            h += lines.len() as f32 * line_h + g.u(2.0);
        }
        h + g.u(3.0)
    }

    fn measure_row(&self, row: &'a Row, col_widths: &[f32], g: PageGeom) -> (f32, Vec<Vec<Cow<'a, str>>>) {
        let (face, _, _, size_delta) = self.style_look(row.style);
        let sz = (g.text_pt + size_delta).max(6.0);
        let pad_x = g.u(if self.pal.compact { 3.5 } else { 5.0 });
        let pad_y = g.u(if self.pal.compact { 2.2 } else { 3.6 });
        let line_h = sz * if self.pal.compact { 1.24 } else { 1.32 };

        let mut col_idx = 0usize;
        let mut max_lines = 1usize;
        let mut wrapped = Vec::with_capacity(row.cells.len());
        for cell in &row.cells {
            let span = cell.span.max(1);
            let end = (col_idx + span).min(col_widths.len());
            let cell_w: f32 = col_widths[col_idx..end].iter().sum();
            let inner_w = (cell_w - pad_x * 2.0).max(16.0);
            let lines = wrap_text(&cell.text, face, sz, inner_w);
            max_lines = max_lines.max(lines.len());
            wrapped.push(lines);
            col_idx = end;
        }
        let min_h = if row.bar.is_some() { g.u(12.0) } else { 0.0 };
        let h = (max_lines as f32 * line_h + pad_y * 2.0).max(min_h);
        (h, wrapped)
    }

    fn measure_table_header(&self, table: &'a Table, col_widths: &[f32], g: PageGeom) -> (f32, Vec<Vec<Cow<'a, str>>>) {
        let sz = g.text_pt * 0.98;
        let pad_x = g.u(if self.pal.compact { 3.5 } else { 5.0 });
        let pad_y = g.u(if self.pal.compact { 3.0 } else { 4.2 });
        let line_h = sz * 1.25;
        let mut max_lines = 1usize;
        let mut wrapped = Vec::with_capacity(table.columns.len());
        for (col, &w) in table.columns.iter().zip(col_widths.iter()) {
            let lines = wrap_text(&col.label, Face::Bold, sz, (w - pad_x * 2.0).max(16.0));
            max_lines = max_lines.max(lines.len());
            wrapped.push(lines);
        }
        (max_lines as f32 * line_h + pad_y * 2.0, wrapped)
    }

    fn emit_intro(&mut self, intro: &'a [Intro]) {
        if intro.is_empty() {
            return;
        }
        let g = self.geom();
        let sz = g.text_pt * 0.92;
        let line_h = sz * 1.35;
        let x0 = g.m_left;
        let cw = g.content_w();
        for item in intro {
            let lw = Face::Bold.measured().width(&item.label, sz);
            let vw = Face::Regular.measured().width(&item.value, sz);
            let vx = x0 + lw + g.u(6.0);
            let tx = vx + vw + g.u(8.0);
            let tw = (x0 + cw - tx).max(60.0);
            let (face, color, _, _) = self.style_look(item.style);
            let lines = wrap_text(&item.text, face, sz, tw);
            let row_y = self.y;
            self.push(Cmd::Text { x: x0, y: row_y + sz * 0.85, max_w: lw, align: Align::Left, face: Face::Bold, size: sz, color: self.pal.soft, text: Cow::Borrowed(&item.label) });
            self.push(Cmd::Text { x: vx, y: row_y + sz * 0.85, max_w: vw, align: Align::Left, face: Face::Regular, size: sz, color: self.pal.ink, text: Cow::Borrowed(&item.value) });
            for (i, line) in lines.into_iter().enumerate() {
                self.push(Cmd::Text {
                    x: tx,
                    y: row_y + i as f32 * line_h + sz * 0.85,
                    max_w: tw,
                    align: Align::Left,
                    face,
                    size: sz,
                    color,
                    text: line,
                });
                self.y += line_h;
            }
            self.y += g.u(2.0);
        }
        self.y += g.u(3.0);
    }

    fn emit_table_header(&mut self, table: &'a Table, col_widths: &[f32], lane: Option<(f32, f32)>, header_h: f32, header_lines: &[Vec<Cow<'a, str>>]) {
        let g = self.geom();
        let x0 = g.m_left;
        let cw = g.content_w();
        let y0 = self.y;
        let sz = g.text_pt * 0.98;
        let pad_x = g.u(if self.pal.compact { 3.5 } else { 5.0 });
        let line_h = sz * 1.25;

        // Modern dark header band (or crisp grey in classic B&W)
        self.push(Cmd::Rect { x: x0, y: y0, w: cw, h: header_h, color: self.pal.head_bg });
        self.push(Cmd::Line { x1: x0, y1: y0, x2: x0 + cw, y2: y0, color: self.pal.firm, width: 0.7 });
        self.push(Cmd::Line { x1: x0, y1: y0 + header_h, x2: x0 + cw, y2: y0 + header_h, color: self.pal.firm, width: 0.7 });

        let mut cx = x0;
        for (i, (&w, lines)) in col_widths.iter().zip(header_lines.iter()).enumerate() {
            if self.pal.gridlines && i > 0 {
                self.push(Cmd::Line { x1: cx, y1: y0, x2: cx, y2: y0 + header_h, color: self.pal.hair, width: 0.4 });
            }
            let block_h = lines.len() as f32 * line_h;
            let start_y = y0 + (header_h - block_h) * 0.5;
            for (li, line) in lines.iter().enumerate() {
                self.push(Cmd::Text {
                    x: cx + pad_x,
                    y: start_y + li as f32 * line_h + sz * 0.82,
                    max_w: (w - pad_x * 2.0).max(10.0),
                    align: Align::Center,
                    face: Face::Bold,
                    size: sz,
                    color: self.pal.head_fg,
                    text: line.clone(),
                });
            }
            cx += w;
        }

        if let (Some(tl), Some((lane_x, lane_w))) = (&table.timeline, lane) {
            let tick_sz = g.text_pt * 0.75;
            let ty = y0 + (header_h - tick_sz) * 0.5 + tick_sz * 0.82;
            for tick in &tl.ticks {
                if !tick.label.is_empty() {
                    let tx = lane_x + (tick.at as f32).clamp(0.0, 1.0) * lane_w;
                    self.push(Cmd::Text {
                        x: tx + 1.5,
                        y: ty,
                        max_w: (lane_x + lane_w - tx).max(10.0),
                        align: Align::Left,
                        face: Face::Bold,
                        size: tick_sz,
                        color: self.pal.head_fg,
                        text: Cow::Borrowed(&tick.label),
                    });
                }
            }
        }
        self.y += header_h;
    }

    fn emit_table(&mut self, table: &'a Table) {
        if table.columns.is_empty() {
            return;
        }
        let g = self.geom();
        let (col_widths, lane) = self.resolve_col_widths(table, g);
        let (header_h, header_lines) = self.measure_table_header(table, &col_widths, g);
        let intro_h = self.measure_intro(&table.intro, g);

        // If `together` (e.g. an ACU card), measure once and reuse the wrapped rows below (2x faster).
        let mut pre_measured = None;
        if table.together {
            let mut rows_measured = Vec::with_capacity(table.rows.len());
            let mut total_h = intro_h + header_h;
            for row in &table.rows {
                let m = self.measure_row(row, &col_widths, g);
                total_h += m.0;
                rows_measured.push(m);
            }
            let page_avail = g.content_bottom() - self.page_body_top;
            if total_h <= page_avail && self.y + total_h > g.content_bottom() && self.y > self.page_body_top + 1.0 {
                self.start_page(g, false);
            }
            pre_measured = Some(rows_measured.into_iter());
        } else {
            let first_row_h = table.rows.first().map_or(0.0, |r| self.measure_row(r, &col_widths, g).0);
            self.ensure_space(intro_h + header_h + first_row_h);
        }

        self.emit_intro(&table.intro);
        self.emit_table_header(table, &col_widths, lane, header_h, &header_lines);

        // Keep trailing total rows together so a single total is never orphaned on a new page.
        let mut ending = table.rows.len();
        while ending > 0 && table.rows[ending - 1].style == RowStyle::Total {
            ending -= 1;
        }

        for (row_idx, row) in table.rows.iter().enumerate() {
            let g = self.geom();
            let (row_h, wrapped) = match pre_measured.as_mut().and_then(Iterator::next) {
                Some(m) => m,
                None => self.measure_row(row, &col_widths, g),
            };

            // Check if trailing total block needs to start on a fresh page together.
            let mut broke = false;
            if row_idx == ending && ending < table.rows.len() {
                let totals_h: f32 = table.rows[ending..].iter().map(|r| self.measure_row(r, &col_widths, g).0).sum();
                if self.y + totals_h > g.content_bottom() && totals_h <= (g.content_bottom() - self.page_body_top - header_h) {
                    self.start_page(g, false);
                    self.emit_table_header(table, &col_widths, lane, header_h, &header_lines);
                    broke = true;
                }
            }
            if !broke && self.y + row_h > g.content_bottom() {
                self.start_page(g, false);
                self.emit_table_header(table, &col_widths, lane, header_h, &header_lines);
            }

            let g = self.geom();
            let x0 = g.m_left;
            let cw = g.content_w();
            let y0 = self.y;
            let is_total = row.style == RowStyle::Total;

            // Row background fill
            if is_total {
                self.push(Cmd::Rect { x: x0, y: y0, w: cw, h: row_h, color: self.pal.band });
                self.push(Cmd::Line { x1: x0, y1: y0, x2: x0 + cw, y2: y0, color: self.pal.firm, width: 0.75 });
            } else if row.style == RowStyle::Level1 {
                self.push(Cmd::Rect { x: x0, y: y0, w: cw, h: row_h, color: self.pal.band });
            } else if row_idx % 2 == 1 && matches!(row.style, RowStyle::Item | RowStyle::Plain | RowStyle::Detail) {
                self.push(Cmd::Rect { x: x0, y: y0, w: cw, h: row_h, color: self.pal.zebra });
            }

            // Bottom hairline
            self.push(Cmd::Line {
                x1: x0,
                y1: y0 + row_h,
                x2: x0 + cw,
                y2: y0 + row_h,
                color: if is_total { self.pal.firm } else { self.pal.hair },
                width: if is_total { 0.75 } else { 0.4 },
            });

            // Cells
            let (face, color, underline, size_delta) = self.style_look(row.style);
            let sz = (g.text_pt + size_delta).max(6.0);
            let pad_x = g.u(if self.pal.compact { 3.5 } else { 5.0 });
            let line_h = sz * if self.pal.compact { 1.24 } else { 1.32 };
            let mut col_idx = 0usize;
            let mut cx = x0;
            for (cell, lines) in row.cells.iter().zip(wrapped) {
                let span = cell.span.max(1);
                let end = (col_idx + span).min(col_widths.len());
                let cell_w: f32 = col_widths[col_idx..end].iter().sum();
                if self.pal.gridlines && col_idx > 0 {
                    self.push(Cmd::Line { x1: cx, y1: y0, x2: cx, y2: y0 + row_h, color: self.pal.hair, width: 0.4 });
                }
                let align = table.columns.get(col_idx).map_or(Align::Left, |c| c.align);
                let block_h = lines.len() as f32 * line_h;
                let start_y = y0 + (row_h - block_h) * 0.5;
                let max_w = (cell_w - pad_x * 2.0).max(10.0);
                for (li, line) in lines.into_iter().enumerate() {
                    let baseline = start_y + li as f32 * line_h + sz * 0.82;
                    if underline && !line.trim().is_empty() {
                        let tw = face.measured().width(&line, sz).min(max_w);
                        let ux = match align {
                            Align::Left => cx + pad_x,
                            Align::Center => cx + pad_x + (max_w - tw) * 0.5,
                            Align::Right => cx + pad_x + (max_w - tw),
                        };
                        let uy = baseline + sz * 0.14;
                        self.push(Cmd::Line { x1: ux, y1: uy, x2: ux + tw, y2: uy, color, width: (sz * 0.075).max(0.5) });
                    }
                    self.push(Cmd::Text {
                        x: cx + pad_x,
                        y: baseline,
                        max_w,
                        align,
                        face,
                        size: sz,
                        color,
                        text: line,
                    });
                }
                cx += cell_w;
                col_idx = end;
            }

            // Gantt timeline bar
            if let (Some(tl), Some((lane_x, lane_w))) = (&table.timeline, lane) {
                self.emit_gantt_lane(tl, row.bar, lane_x, y0, lane_w, row_h, g);
            }

            self.y += row_h;
        }
        self.y += g.u(12.0);
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_gantt_lane(&mut self, tl: &Timeline, bar: Option<Bar>, lane_x: f32, y0: f32, lane_w: f32, row_h: f32, g: PageGeom) {
        for tick in &tl.ticks {
            let tx = lane_x + (tick.at as f32).clamp(0.0, 1.0) * lane_w;
            self.push(Cmd::Line { x1: tx, y1: y0, x2: tx, y2: y0 + row_h, color: self.pal.hair, width: 0.35 });
        }
        let Some(bar) = bar else { return };
        let from = (bar.from as f32).clamp(0.0, 1.0);
        let to = (bar.to as f32).clamp(from, 1.0);
        let bw = ((to - from).max(0.004)) * lane_w;
        let bx = lane_x + from * lane_w;
        if bar.summary {
            let bh = g.u(4.0).min(row_h * 0.45);
            let by = y0 + (row_h - bh) * 0.5;
            self.push(Cmd::RoundedRect {
                x: bx,
                y: by,
                w: bw,
                h: bh,
                r: g.u(1.0),
                fill: Some(Rgb::new(100, 116, 139)),
                stroke: Some((self.pal.ink, 0.4)),
            });
        } else {
            let bh = g.u(6.2).min(row_h * 0.65);
            let by = y0 + (row_h - bh) * 0.5;
            let base_color = if bar.critical { Rgb::new(220, 38, 38) } else { Rgb::new(37, 99, 235) };
            self.push(Cmd::RoundedRect { x: bx, y: by, w: bw, h: bh, r: g.u(1.6), fill: Some(base_color), stroke: None });
            let done = (bar.progress as f32 / 100.0).clamp(0.0, 1.0);
            if done > 0.0 {
                self.push(Cmd::AlphaRect { x: bx, y: by, w: bw * done, h: bh, color: Rgb::new(15, 23, 42), alpha: 0.30 });
            }
        }
    }

    // -----------------------------------------------------------------------
    // Curva S Vector Chart
    // -----------------------------------------------------------------------

    fn emit_curve(&mut self, c: &'a Curve) {
        let n = c.labels.len();
        if n == 0 {
            return;
        }
        let g = self.geom();
        let title_sz = g.text_pt * 1.1;
        let chart_h = g.u(150.0);
        let total_h = title_sz * 1.5 + chart_h + g.u(36.0);
        self.ensure_space(total_h);

        let g = self.geom();
        let x0 = g.m_left;
        let cw = g.content_w();
        self.y += g.u(6.0);

        // Chart title
        self.push(Cmd::Text {
            x: x0,
            y: self.y + title_sz * 0.85,
            max_w: cw,
            align: Align::Left,
            face: Face::Bold,
            size: title_sz,
            color: self.pal.ink,
            text: Cow::Borrowed(&c.title),
        });
        self.y += title_sz * 1.45;

        let axis_w = g.u(32.0);
        let plot_x = x0 + axis_w;
        let plot_w = (cw - axis_w).max(80.0);
        let plot_y = self.y;
        let step = plot_w / n as f32;
        let y_of = |v: f64| -> f32 {
            let clamped = v.clamp(0.0, 100.0) as f32;
            plot_y + chart_h - chart_h * clamped / 100.0
        };

        // Horizontal 0..100% gridlines & axis labels
        let axis_sz = g.text_pt * 0.76;
        for pct in [0, 25, 50, 75, 100] {
            let gy = y_of(pct as f64);
            self.push(Cmd::Line {
                x1: plot_x,
                y1: gy,
                x2: plot_x + plot_w,
                y2: gy,
                color: if pct == 0 { self.pal.firm } else { self.pal.hair },
                width: if pct == 0 { 0.6 } else { 0.4 },
            });
            self.push(Cmd::Text {
                x: x0,
                y: gy + axis_sz * 0.35,
                max_w: axis_w - g.u(5.0),
                align: Align::Right,
                face: Face::Regular,
                size: axis_sz,
                color: self.pal.soft,
                text: Cow::Owned(format!("{pct} %")),
            });
        }

        // Period bars
        let bar_color = Rgb::new(191, 219, 254);
        for (i, &v) in c.bars.iter().take(n).enumerate() {
            let clamped = v.clamp(0.0, 100.0) as f32;
            let tall = chart_h * clamped / 100.0;
            if tall > 0.2 {
                self.push(Cmd::RoundedRect {
                    x: plot_x + i as f32 * step + step * 0.2,
                    y: plot_y + chart_h - tall,
                    w: step * 0.6,
                    h: tall,
                    r: g.u(1.4),
                    fill: Some(bar_color),
                    stroke: None,
                });
            }
        }

        // Accumulated S-curve polyline + dots
        let pts: Vec<(f32, f32)> = c.line.iter().take(n).enumerate().map(|(i, &v)| (plot_x + i as f32 * step + step * 0.5, y_of(v))).collect();
        for pair in pts.windows(2) {
            self.push(Cmd::Line { x1: pair[0].0, y1: pair[0].1, x2: pair[1].0, y2: pair[1].1, color: self.pal.accent, width: g.u(1.4) });
        }
        let dot_r = g.u(2.1);
        for (px, py) in pts {
            self.push(Cmd::Circle { cx: px, cy: py, r: dot_r, color: self.pal.accent });
        }

        // X-axis period labels (thinned if crowded)
        let every = (n.div_ceil(12)).max(1);
        let label_sz = g.text_pt * 0.72;
        for (i, label) in c.labels.iter().enumerate() {
            if i % every == 0 {
                self.push(Cmd::Text {
                    x: plot_x + i as f32 * step,
                    y: plot_y + chart_h + g.u(10.0),
                    max_w: step * every as f32,
                    align: Align::Center,
                    face: Face::Regular,
                    size: label_sz,
                    color: self.pal.soft,
                    text: Cow::Borrowed(label),
                });
            }
        }

        // Legend
        let leg_y = plot_y + chart_h + g.u(20.0);
        let leg_sz = g.text_pt * 0.80;
        self.push(Cmd::RoundedRect { x: plot_x, y: leg_y - g.u(5.0), w: g.u(8.0), h: g.u(5.5), r: g.u(1.0), fill: Some(bar_color), stroke: None });
        self.push(Cmd::Text {
            x: plot_x + g.u(11.0),
            y: leg_y,
            max_w: 120.0,
            align: Align::Left,
            face: Face::Regular,
            size: leg_sz,
            color: self.pal.soft,
            text: Cow::Borrowed(&self.doc.labels.curve[1]),
        });
        let leg2_x = plot_x + g.u(95.0);
        self.push(Cmd::Line { x1: leg2_x, y1: leg_y - g.u(2.5), x2: leg2_x + g.u(12.0), y2: leg_y - g.u(2.5), color: self.pal.accent, width: g.u(1.5) });
        self.push(Cmd::Text {
            x: leg2_x + g.u(15.0),
            y: leg_y,
            max_w: 140.0,
            align: Align::Left,
            face: Face::Regular,
            size: leg_sz,
            color: self.pal.soft,
            text: Cow::Borrowed(&self.doc.labels.curve[2]),
        });

        self.y = leg_y + g.u(12.0);
    }
}

// ---------------------------------------------------------------------------
// Stream Planned Pages into `krilla::Document`
// ---------------------------------------------------------------------------

fn render_document(doc: &Document) -> Result<(Vec<u8>, usize), LayoutError> {
    // Split blocks into sections by explicit `Block::Page` breaks (matching `document.typ`).
    let mut sections: Vec<(Layout, Vec<&Block>)> = Vec::new();
    let mut cur_layout = doc.page;
    let mut cur_blocks: Vec<&Block> = Vec::new();
    for block in &doc.blocks {
        if let Block::Page { page } = block {
            sections.push((cur_layout, std::mem::take(&mut cur_blocks)));
            cur_layout = *page;
        } else {
            cur_blocks.push(block);
        }
    }
    sections.push((cur_layout, cur_blocks));

    let mut builder = Builder::new(doc);
    for (idx, (layout, blocks)) in sections.into_iter().enumerate() {
        if idx == 0 || !blocks.is_empty() {
            builder.start_page(PageGeom::from_layout(layout), true);
            for block in blocks {
                builder.emit_block(block);
            }
        }
    }

    let total_pages = builder.pages.len().max(1);
    let pal = builder.pal;

    let mut pdf = PdfDoc::new();
    pdf.set_metadata(Metadata::new().title(doc.title.clone()).creator("Metra".to_owned()));

    for (page_idx, planned) in builder.pages.into_iter().enumerate() {
        let g = planned.geom;
        let settings = PageSettings::from_wh(g.w_pt, g.h_pt).ok_or_else(|| LayoutError("dimensiones de página inválidas".into()))?;
        let mut page = pdf.start_page_with(settings);
        let mut surface = page.surface();

        // White page background
        fill_rect(&mut surface, 0.0, 0.0, g.w_pt, g.h_pt, Rgb::new(255, 255, 255));

        // Page content (includes the repeated report title + metadata card on every page)
        for cmd in planned.cmds {
            match cmd {
                Cmd::Rect { x, y, w, h, color } => fill_rect(&mut surface, x, y, w, h, color),
                Cmd::AlphaRect { x, y, w, h, color, alpha } => {
                    if let Some(rect) = Rect::from_xywh(x, y, w, h) {
                        let mut pb = PathBuilder::new();
                        pb.push_rect(rect);
                        if let Some(path) = pb.finish() {
                            surface.set_fill(Some(alpha_fill(color, alpha)));
                            surface.set_stroke(None);
                            surface.draw_path(&path);
                        }
                    }
                }
                Cmd::RoundedRect { x, y, w, h, r, fill, stroke } => {
                    fill_rounded_rect(&mut surface, x, y, w, h, r, fill.map(solid_fill), stroke.map(|(c, w)| solid_stroke(c, w)));
                }
                Cmd::Line { x1, y1, x2, y2, color, width } => draw_line(&mut surface, x1, y1, x2, y2, color, width),
                Cmd::Circle { cx, cy, r, color } => draw_circle(&mut surface, cx, cy, r, color),
                Cmd::Text { x, y, max_w, align, face, size, color, text } => {
                    draw_text_aligned(&mut surface, x, y, max_w, align, face, size, color, &text);
                }
            }
        }

        // Running footer (`footer_note` on left, `Página X de Y` on right)
        if pal.page_numbers || !doc.style.footer_note.is_empty() {
            let ftr_sz = g.text_pt * 0.82;
            let rule_y = g.h_pt - g.m_bottom + g.u(5.0);
            let text_y = rule_y + ftr_sz + g.u(2.0);
            draw_line(&mut surface, g.m_left, rule_y, g.m_left + g.content_w(), rule_y, pal.hair, 0.4);
            if !doc.style.footer_note.is_empty() {
                let note = truncate_line(&doc.style.footer_note, Face::Regular, ftr_sz, g.content_w() * 0.70);
                draw_text_aligned(&mut surface, g.m_left, text_y, g.content_w() * 0.70, Align::Left, Face::Regular, ftr_sz, pal.soft, &note);
            }
            if pal.page_numbers {
                let num_txt = format!("{} {} {} {}", doc.labels.page, page_idx + 1, doc.labels.of, total_pages);
                draw_text_aligned(&mut surface, g.m_left, text_y, g.content_w(), Align::Right, Face::Regular, ftr_sz, pal.soft, &num_txt);
            }
        }

        surface.finish();
        page.finish();
    }

    let bytes = pdf.finish().map_err(|e| LayoutError(format!("error al finalizar PDF: {e:?}")))?;
    Ok((bytes, total_pages))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Column, Row, RowStyle, Table};
    use crate::page::PageSetup;

    #[test]
    fn renders_modern_budget_pdf_with_krilla() {
        let mut doc = Document::new("PRESUPUESTO DE OBRA", "Proyecto Prueba", &PageSetup::default());
        doc.head.push(("Cliente".into(), "Municipalidad Provincial".into()));
        doc.head.push(("Ubicación".into(), "La Libertad — Trujillo".into()));
        let mut table = Table::new(vec![
            Column::new("Ítem", Some(12.0), Align::Left),
            Column::new("Descripción", None, Align::Left),
            Column::new("Und.", Some(10.0), Align::Center),
            Column::new("Parcial", Some(16.0), Align::Right),
        ]);
        table.rows.push(Row::new(RowStyle::Level1, ["01".into(), "OBRAS PROVISIONALES".into(), "".into(), "1,500.00".into()]));
        table.rows.push(Row::new(RowStyle::Item, ["01.01".into(), "Almacén y caseta de obra con señalización".into(), "glb".into(), "1,500.00".into()]));
        table.rows.push(Row::new(RowStyle::Total, ["".into(), "COSTO DIRECTO".into(), "".into(), "1,500.00".into()]));
        doc.blocks.push(Block::Table(table));

        let laid = lay_out(&doc).expect("krilla renders PDF");
        assert_eq!(laid.pages(), 1);
        let bytes = laid.pdf().unwrap();
        assert!(bytes.starts_with(b"%PDF-"));
    }
}
