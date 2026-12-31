//! Clean, self-contained HTML5 + CSS `@media print` renderer for [`metra_documento::Document`].
//!
//! Ideal for wide landscape reports (Gastos Generales, Fórmula Polinómica, Cronograma / Gantt,
//! Curva S) where the user can interactively pick A4/A3/Carta, orientation, and text scale in
//! their browser before printing or saving as PDF.

use std::fmt::Write;

use crate::document::{Align, Block, Curve, Document, RowStyle, Table};

/// Writes HTML-escaped text directly into `out` with zero intermediate allocations.
fn write_esc(out: &mut String, s: &str) {
    let mut start = 0;
    for (idx, ch) in s.char_indices() {
        let rep = match ch {
            '&' => "&amp;",
            '<' => "&lt;",
            '>' => "&gt;",
            '"' => "&quot;",
            _ => continue,
        };
        if idx > start {
            out.push_str(&s[start..idx]);
        }
        out.push_str(rep);
        start = idx + ch.len_utf8();
    }
    if start < s.len() {
        out.push_str(&s[start..]);
    }
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    write_esc(&mut out, s);
    out
}

/// Infers the closest standard paper key from `Document::page` dimensions (mm).
fn detect_paper(w: f32, h: f32) -> &'static str {
    let (short, long) = if w <= h { (w, h) } else { (h, w) };
    let candidates: [(&str, f32, f32); 5] = [
        ("A4", 210.0, 297.0),
        ("letter", 215.9, 279.4),
        ("A3", 297.0, 420.0),
        ("A2", 420.0, 594.0),
        ("A1", 594.0, 841.0),
    ];
    candidates
        .into_iter()
        .min_by(|a, b| {
            let da = (a.1 - short).abs() + (a.2 - long).abs();
            let db = (b.1 - short).abs() + (b.2 - long).abs();
            da.total_cmp(&db)
        })
        .map_or("A4", |c| c.0)
}

/// Maximum table rows rendered in live HTML preview (~3–4 pages) to keep browser RAM minimal.
const MAX_PREVIEW_ROWS: usize = 110;
/// Maximum separate tables (e.g. ACUs) rendered in live HTML preview (~3–4 pages).
const MAX_PREVIEW_TABLES: usize = 10;

/// Renders `doc` into a standalone HTML document with real-time interactive print toolbar and `@page` CSS rules.
pub fn render(doc: &Document) -> String {
    render_live(doc, false)
}

/// Renders `doc` into a lightweight interactive HTML preview (capped to ~3–4 pages when `bridge`
/// is `true` so huge reports never bloat browser RAM). Clicking **Guardar PDF** sends the active
/// ephemeral settings as JSON (`POST /save`) so Metra renders the 100% complete vector PDF via `krilla`.
pub fn render_live(doc: &Document, bridge: bool) -> String {
    let landscape = doc.page.width > doc.page.height;
    let orient = if landscape { "landscape" } else { "portrait" };
    let paper = detect_paper(doc.page.width, doc.page.height);
    let style_key = match doc.style.theme.as_str() {
        "classic" => "classic",
        "compact" => "compact",
        _ => "modern",
    };
    let classic = style_key == "classic";
    let compact = style_key == "compact";
    let base_pt = doc.page.text.clamp(6.0, 14.0);
    let pt_key = (base_pt.round() as u8).clamp(7, 12);
    let m = doc.page.margins;
    let avg_margin = (f32::from(m[0]) + f32::from(m[1]) + f32::from(m[2]) + f32::from(m[3])) * 0.25;
    let margin_key = if avg_margin <= 10.5 {
        "narrow"
    } else if avg_margin >= 17.5 {
        "wide"
    } else {
        "normal"
    };
    let action_btn = if bridge {
        r#"<button class="btn-print" id="btn-save" onclick="savePdf()">Guardar PDF</button>"#
    } else {
        r#"<button class="btn-print" onclick="window.print()">Guardar PDF</button>"#
    };

    let mut html = String::with_capacity(32_768);
    let _ = write!(
        html,
        r#"<!DOCTYPE html>
<html lang="{lang}">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>{title} — Metra</title>
<style id="page-style">
@page {{ size: {paper} {orient}; margin: {mt}mm {mr}mm {mb}mm {ml}mm; }}
</style>
<style>
:root {{
  --ink: {ink}; --muted: {muted}; --line: {line}; --firm: {firm};
  --band: {band}; --accent: {accent}; --head-bg: {head_bg}; --head-fg: {head_fg};
  --font-size: {base_pt:.1}pt;
  --th-pad: {th_pad}; --td-pad: {td_pad};
}}
* {{ box-sizing: border-box; -webkit-print-color-adjust: exact; print-color-adjust: exact; }}
body {{ margin: 0; background: #cbd5e1; color: var(--ink); font-family: "Segoe UI", system-ui, -apple-system, Arial, sans-serif; font-size: var(--font-size); line-height: 1.35; }}
.toolbar {{ position: sticky; top: 0; z-index: 100; display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 10px; padding: 10px 18px; background: #0f172a; color: #f8fafc; box-shadow: 0 2px 10px rgba(15,23,42,.25); }}
.toolbar-brand {{ display: flex; align-items: center; gap: 8px; font-weight: 700; font-size: 14px; }}
.toolbar-badge {{ background: #2563eb; color: #fff; font-size: 11px; font-weight: 600; padding: 2px 8px; border-radius: 999px; }}
.toolbar-dim {{ background: #1e293b; color: #94a3b8; font-size: 11px; font-weight: 600; padding: 2px 8px; border-radius: 6px; border: 1px solid #334155; }}
.toolbar-controls {{ display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }}
.toolbar label {{ display: flex; align-items: center; gap: 5px; font-size: 12px; color: #cbd5e1; }}
.toolbar select {{ background: #1e293b; color: #f8fafc; border: 1px solid #334155; border-radius: 6px; padding: 4px 7px; font-size: 12px; cursor: pointer; }}
.btn-print {{ background: #2563eb; color: #fff; border: none; border-radius: 7px; padding: 6px 14px; font-size: 13px; font-weight: 600; cursor: pointer; }}
.btn-print:hover {{ background: #1d4ed8; }}
.btn-print:disabled {{ opacity: 0.65; cursor: wait; }}
.preview-more {{ margin: 12px 0 6px; padding: 8px 12px; border-radius: 6px; background: #eff6ff; border: 0.5pt solid #bfdbfe; color: #1e40af; font-size: 0.88em; text-align: center; }}
.stage {{ width: 100%; overflow-x: auto; padding: 18px 16px 32px; display: flex; justify-content: center; }}
.sheet {{ width: {sheet_w}mm; min-height: {sheet_h}mm; padding: {mt}mm {mr}mm {mb}mm {ml}mm; background: #fff; box-shadow: 0 10px 30px rgba(15,23,42,.20); border-radius: 3px; transition: width 140ms ease, padding 140ms ease; transform-origin: top center; }}
h1 {{ margin: 0 0 4px; font-size: 1.55em; font-weight: 800; color: var(--ink); }}
.accent-rule {{ height: 1.5pt; background: var(--accent); margin-bottom: 10px; }}
.meta-card {{ background: var(--band); border: 0.5pt solid var(--line); border-radius: 4px; padding: 6px 10px; margin-bottom: 12px; display: flex; flex-direction: column; gap: 3px; font-size: 0.88em; }}
.meta-row {{ display: flex; align-items: baseline; justify-content: space-between; gap: 14px; }}
.meta-pair {{ display: flex; align-items: baseline; gap: 8px; flex: 1; min-width: 0; }}
.meta-k {{ color: var(--muted); font-weight: 700; white-space: nowrap; min-width: 68px; }}
.meta-date {{ display: flex; align-items: baseline; gap: 6px; flex: none; white-space: nowrap; }}
.meta-date strong {{ color: var(--ink); font-weight: 700; }}
table.page-frame {{ width: 100%; border-collapse: collapse; margin: 0; }}
table.page-frame > thead > tr > td, table.page-frame > tbody > tr > td {{ padding: 0; border: none; background: transparent; }}
table.data {{ width: 100%; border-collapse: collapse; margin-bottom: 14px; font-variant-numeric: tabular-nums; }}
thead {{ display: table-header-group; }}
tr {{ break-inside: avoid; page-break-inside: avoid; }}
table.data th {{ background: var(--head-bg); color: var(--head-fg); font-weight: 700; font-size: 0.98em; padding: var(--th-pad); border-top: 0.7pt solid var(--firm); border-bottom: 0.7pt solid var(--firm); text-align: center; {grid_border} }}
table.data td {{ padding: var(--td-pad); border-bottom: 0.4pt solid var(--line); vertical-align: middle; {grid_border} }}
.al {{ text-align: left; }} .ac {{ text-align: center; }} .ar {{ text-align: right; white-space: nowrap; }}
tr.total td {{ background: var(--band); border-top: 0.75pt solid var(--firm); border-bottom: 0.75pt solid var(--firm); font-weight: 700; }}
tr.lvl1 td {{ background: var(--band); }}
.intro {{ display: grid; grid-template-columns: auto auto 1fr; gap: 2px 8px; margin-bottom: 4px; font-size: 0.92em; }}
.intro-k {{ color: var(--muted); font-weight: 700; }}
.words {{ font-weight: 700; margin: 6px 0; }}
.heading {{ text-align: center; font-weight: 800; font-size: 1.18em; color: var(--accent); margin: 12px 0 6px; }}
.mono {{ font-family: "Consolas", "Liberation Mono", monospace; font-size: 0.92em; white-space: pre-wrap; margin: 6px 0; }}
.note {{ color: var(--muted); font-size: 0.92em; margin: 4px 0 6px; }}
.page-break {{ page-break-before: always; break-before: page; }}
.lane {{ position: relative; height: 12pt; width: 100%; }}
.lane-tick {{ position: absolute; top: 0; bottom: 0; border-left: 0.4pt solid var(--line); }}
.lane-bar {{ position: absolute; top: 3pt; height: 6pt; border-radius: 1.6pt; overflow: hidden; }}
.lane-sum {{ position: absolute; top: 4pt; height: 4pt; border-radius: 1pt; background: #64748b; border: 0.4pt solid var(--ink); }}
.lane-done {{ height: 100%; background: rgba(15,23,42,.30); }}
.chart-box {{ margin: 12px 0; break-inside: avoid; }}
.chart-title {{ font-weight: 700; font-size: 1.1em; margin: 0 0 6px; }}
.doc-footer {{ margin-top: 14px; padding-top: 6px; border-top: 0.5pt solid var(--line); display: flex; justify-content: space-between; font-size: 0.82em; color: var(--muted); }}
@media print {{
  body {{ background: #fff; }}
  .toolbar {{ display: none !important; }}
  .stage {{ padding: 0 !important; overflow: visible !important; display: block !important; }}
  .sheet {{ width: auto !important; min-height: 0 !important; margin: 0 !important; padding: 0 !important; box-shadow: none !important; border-radius: 0 !important; zoom: 1 !important; }}
}}
</style>
</head>
<body>
<div class="toolbar">
  <div class="toolbar-brand">
    <span>metra</span>
    <span class="toolbar-badge">{title}</span>
    <span class="toolbar-dim" id="dim-badge"></span>
  </div>
  <div class="toolbar-controls">
    <label>Papel <select id="paper" onchange="up()">
      <option value="A4" {p_a4}>A4</option>
      <option value="A3" {p_a3}>A3</option>
      <option value="letter" {p_lt}>Carta</option>
      <option value="A2" {p_a2}>A2</option>
      <option value="A1" {p_a1}>A1</option>
    </select></label>
    <label>Orientación <select id="orient" onchange="up()">
      <option value="portrait" {sel_p}>Vertical</option>
      <option value="landscape" {sel_l}>Horizontal</option>
    </select></label>
    <label>Márgenes <select id="margins" onchange="up()">
      <option value="narrow" {m_n}>Estrecho</option>
      <option value="normal" {m_m}>Normal</option>
      <option value="wide" {m_w}>Amplio</option>
    </select></label>
    <label>Texto <select id="sz" onchange="up()">
      <option value="7" {s_7}>7 pt</option>
      <option value="8" {s_8}>8 pt</option>
      <option value="9" {s_9}>9 pt</option>
      <option value="10" {s_10}>10 pt</option>
      <option value="11" {s_11}>11 pt</option>
      <option value="12" {s_12}>12 pt</option>
    </select></label>
    <label>Zoom <select id="zoom" onchange="up()">
      <option value="fit" selected>Ajustar</option>
      <option value="0.75">75%</option>
      <option value="1">100%</option>
      <option value="1.25">125%</option>
    </select></label>
    {action_btn}
  </div>
</div>
<div class="stage">
<main class="sheet" id="sheet">
<table class="page-frame">
<thead><tr><td>
<h1>{title}</h1>
<div class="accent-rule"></div>
"#,
        lang = esc(&doc.labels.lang),
        title = esc(&doc.title),
        paper = paper,
        orient = orient,
        mt = m[0],
        mr = m[1],
        mb = m[2],
        ml = m[3],
        ink = if classic { "#121212" } else { "#0f172a" },
        muted = if classic { "#5a5a5a" } else { "#64748b" },
        line = if classic { "#c3c3c3" } else { "#e2e8f0" },
        firm = if classic { "#121212" } else { "#475569" },
        band = if classic { "#f2f2f2" } else { "#f8fafc" },
        accent = if classic { "#121212" } else { "#4a77a8" },
        head_bg = if classic { "#e2e2e2" } else if compact { "#dbe2ea" } else { "#cbd5e1" },
        head_fg = if classic { "#121212" } else { "#0f172a" },
        base_pt = base_pt,
        sheet_w = doc.page.width,
        sheet_h = doc.page.height,
        th_pad = if compact { "3pt 4pt" } else { "4.5pt 5.5pt" },
        td_pad = if compact { "2.2pt 4pt" } else { "3.5pt 5.5pt" },
        grid_border = if doc.style.gridlines { "border-left: 0.4pt solid var(--line);" } else { "" },
        p_a4 = if paper == "A4" { "selected" } else { "" },
        p_a3 = if paper == "A3" { "selected" } else { "" },
        p_lt = if paper == "letter" { "selected" } else { "" },
        p_a2 = if paper == "A2" { "selected" } else { "" },
        p_a1 = if paper == "A1" { "selected" } else { "" },
        sel_p = if !landscape { "selected" } else { "" },
        sel_l = if landscape { "selected" } else { "" },
        m_n = if margin_key == "narrow" { "selected" } else { "" },
        m_m = if margin_key == "normal" { "selected" } else { "" },
        m_w = if margin_key == "wide" { "selected" } else { "" },
        s_7 = if pt_key == 7 { "selected" } else { "" },
        s_8 = if pt_key == 8 { "selected" } else { "" },
        s_9 = if pt_key == 9 { "selected" } else { "" },
        s_10 = if pt_key == 10 { "selected" } else { "" },
        s_11 = if pt_key == 11 { "selected" } else { "" },
        s_12 = if pt_key == 12 { "selected" } else { "" },
        action_btn = action_btn,
    );

    if !doc.head.is_empty() {
        html.push_str("<div class=\"meta-card\">");
        if doc.head.len() >= 3 {
            let (pk, pv) = &doc.head[0];
            let (ck, cv) = &doc.head[1];
            let (dk, dv) = &doc.head[2];
            let _ = write!(html, "<div class=\"meta-row\"><div class=\"meta-pair\"><span class=\"meta-k\">{}</span><span>{}</span></div></div>", esc(pk), esc(pv));
            let _ = write!(
                html,
                "<div class=\"meta-row\"><div class=\"meta-pair\"><span class=\"meta-k\">{}</span><span>{}</span></div><div class=\"meta-date\"><span class=\"meta-k\" style=\"min-width:auto\">{}</span><strong>{}</strong></div></div>",
                esc(ck),
                esc(cv),
                esc(dk),
                esc(dv)
            );
            for (k, v) in &doc.head[3..] {
                let _ = write!(html, "<div class=\"meta-row\"><div class=\"meta-pair\"><span class=\"meta-k\">{}</span><span>{}</span></div></div>", esc(k), esc(v));
            }
        } else {
            for (k, v) in &doc.head {
                let _ = write!(html, "<div class=\"meta-row\"><div class=\"meta-pair\"><span class=\"meta-k\">{}</span><span>{}</span></div></div>", esc(k), esc(v));
            }
        }
        html.push_str("</div>");
    }
    html.push_str("</td></tr></thead><tbody><tr><td>");

    let mut rows_shown = 0usize;
    let mut tables_shown = 0usize;
    let mut truncated = false;
    let mut cut_at = doc.blocks.len();
    for (idx, block) in doc.blocks.iter().enumerate() {
        if bridge && (rows_shown >= MAX_PREVIEW_ROWS || tables_shown >= MAX_PREVIEW_TABLES) {
            truncated = true;
            cut_at = idx;
            break;
        }
        match block {
            Block::Table(table) => {
                let remaining = if bridge { Some(MAX_PREVIEW_ROWS.saturating_sub(rows_shown)) } else { None };
                let (written, cut) = write_table(&mut html, doc, table, remaining);
                rows_shown += written;
                tables_shown += 1;
                if cut {
                    truncated = true;
                    cut_at = idx + 1;
                    break;
                }
            }
            Block::Words { text } => {
                let _ = write!(html, "<div class=\"words\">{}</div>", esc(text));
            }
            Block::Heading { text } => {
                let _ = write!(html, "<div class=\"heading\">{}</div>", esc(text));
            }
            Block::Mono { lines } => {
                html.push_str("<div class=\"mono\">");
                for (i, line) in lines.iter().enumerate() {
                    if i > 0 {
                        html.push('\n');
                    }
                    html.push_str(&esc(line));
                }
                html.push_str("</div>");
            }
            Block::Note { text } => {
                let _ = write!(html, "<div class=\"note\">{}</div>", esc(text));
            }
            Block::Page { .. } => {
                html.push_str("<div class=\"page-break\"></div>");
            }
            Block::Curve(curve) => write_curve(&mut html, doc, curve),
        }
    }
    if truncated {
        html.push_str(
            "<div class=\"preview-more\">Vista previa rápida (solo primeras páginas para mantener mínimo consumo de memoria). Al presionar <strong>Guardar PDF</strong> se genera el documento completo con <strong>krilla</strong>.</div>",
        );
        // Always show the Pie de presupuesto and total-in-words ("SON: …") even when the body was truncated.
        for block in &doc.blocks[cut_at..] {
            match block {
                Block::Table(table) if table.rows.iter().any(|r| matches!(r.style, RowStyle::Pie)) => {
                    let _ = write_table(&mut html, doc, table, None);
                }
                Block::Words { text } => {
                    let _ = write!(html, "<div class=\"words\">{}</div>", esc(text));
                }
                _ => {}
            }
        }
    }

    let _ = write!(
        html,
        r#"</td></tr></tbody></table><footer class="doc-footer"><span>{footer}</span><span>Metra</span></footer></main></div>
<script>
const PAPERS={{A4:[210,297,'A4'],A3:[297,420,'A3'],letter:[215.9,279.4,'Carta'],A2:[420,594,'A2'],A1:[594,841,'A1']}};
const MARGINS={{narrow:[8,8,8,8],normal:[14,14,14,14],wide:[20,20,20,20]}};
function cfg(){{
  return {{
    paper:document.getElementById('paper').value,
    orient:document.getElementById('orient').value,
    margins:document.getElementById('margins').value,
    text_pt:parseInt(document.getElementById('sz').value,10)||9
  }};
}}
function up(){{
  const c=cfg();
  const zMode=document.getElementById('zoom').value;
  const dim=PAPERS[c.paper]||PAPERS.A4;
  const w=c.orient==='landscape'?dim[1]:dim[0];
  const h=c.orient==='landscape'?dim[0]:dim[1];
  const m=MARGINS[c.margins]||MARGINS.normal;
  document.documentElement.style.setProperty('--font-size',c.text_pt+'pt');
  const sheet=document.getElementById('sheet');
  sheet.style.width=w+'mm';
  sheet.style.minHeight=h+'mm';
  sheet.style.padding=m[0]+'mm '+m[1]+'mm '+m[2]+'mm '+m[3]+'mm';
  const avail=Math.max(320,window.innerWidth-40);
  const pxW=w*(96/25.4);
  const z=zMode==='fit'?Math.min(1,avail/pxW):parseFloat(zMode);
  sheet.style.zoom=z.toFixed(3);
  document.getElementById('page-style').textContent='@page{{size:'+c.paper+' '+c.orient+';margin:'+m[0]+'mm '+m[1]+'mm '+m[2]+'mm '+m[3]+'mm;}}';
  document.getElementById('dim-badge').textContent=dim[2]+' '+(c.orient==='landscape'?'Horizontal':'Vertical')+' · '+Math.round(w)+' × '+Math.round(h)+' mm';
}}
async function savePdf(){{
  const btn=document.getElementById('btn-save');
  if(!btn||btn.disabled)return;
  btn.disabled=true;
  btn.textContent='Elige carpeta…';
  try{{
    const r=await fetch('/save',{{method:'POST',headers:{{'Content-Type':'application/json'}},body:JSON.stringify(cfg())}});
    const j=await r.json().catch(()=>({{}}));
    if(r.ok&&j.ok){{
      btn.textContent='PDF guardado ✓';
      setTimeout(()=>{{btn.textContent='Guardar PDF';btn.disabled=false;}},1800);
      return;
    }}
    if(j.cancelled){{
      btn.textContent='Guardar PDF';
      btn.disabled=false;
      return;
    }}
    btn.textContent='Error al guardar';
  }}catch(_){{
    btn.textContent='Error de conexión';
  }}
  setTimeout(()=>{{btn.textContent='Guardar PDF';btn.disabled=false;}},2000);
}}
window.addEventListener('resize',up);
window.addEventListener('pagehide',()=>{{if(navigator.sendBeacon)navigator.sendBeacon('/close');}});
up();
</script></body></html>"#,
        footer = esc(&doc.style.footer_note),
    );
    html
}

fn align_class(align: Align) -> &'static str {
    match align {
        Align::Left => "al",
        Align::Center => "ac",
        Align::Right => "ar",
    }
}

fn write_table(html: &mut String, doc: &Document, table: &Table, max_rows: Option<usize>) -> (usize, bool) {
    if !table.intro.is_empty() {
        html.push_str("<div class=\"intro\">");
        for item in &table.intro {
            let look = doc.levels.look(item.style);
            let mut st = String::new();
            if look.bold {
                st.push_str("font-weight:700;");
            }
            if let Some([r, g, b]) = look.color {
                let _ = write!(st, "color:rgb({r},{g},{b});");
            }
            let _ = write!(html, "<div class=\"intro-k\">{}</div><div>{}</div><div style=\"{st}\">{}</div>", esc(&item.label), esc(&item.value), esc(&item.text));
        }
        html.push_str("</div>");
    }

    let wrap_style = if table.together { " style=\"break-inside:avoid;\"" } else { "" };
    let _ = write!(html, "<table class=\"data\"{wrap_style}><thead><tr>");
    for col in &table.columns {
        if let Some(w) = col.width {
            let _ = write!(html, "<th style=\"width:{w:.1}%\">{}</th>", esc(&col.label));
        } else {
            let _ = write!(html, "<th>{}</th>", esc(&col.label));
        }
    }
    if let Some(tl) = &table.timeline {
        let _ = write!(html, "<th style=\"width:{:.1}%;padding:0;\"><div class=\"lane\">", tl.width);
        for tick in &tl.ticks {
            if !tick.label.is_empty() {
                let _ = write!(html, "<span style=\"position:absolute;left:{:.2}%;top:2pt;font-size:0.8em;\">{}</span>", tick.at * 100.0, esc(&tick.label));
            }
        }
        html.push_str("</div></th>");
    }
    html.push_str("</tr></thead><tbody>");

    let (head_rows, tail_rows, omitted) = match max_rows {
        Some(limit) if table.rows.len() > limit => {
            let tail_count = table.rows.iter().rev().take_while(|r| matches!(r.style, RowStyle::Total | RowStyle::Pie)).count();
            let tail_start = table.rows.len().saturating_sub(tail_count);
            let head_end = limit.min(tail_start);
            let omitted = tail_start.saturating_sub(head_end);
            (&table.rows[..head_end], &table.rows[tail_start..], omitted)
        }
        _ => (table.rows.as_slice(), &[][..], 0),
    };
    let col_count = table.columns.len() + usize::from(table.timeline.is_some());
    let write_row = |html: &mut String, row: &crate::document::Row| {
        let look = doc.levels.look(row.style);
        let cls = match row.style {
            RowStyle::Total => " class=\"total\"",
            RowStyle::Level1 => " class=\"lvl1\"",
            _ => "",
        };
        html.push_str("<tr");
        html.push_str(cls);
        if look.bold || look.underline || look.color.is_some() || look.size_delta != 0 {
            html.push_str(" style=\"");
            if look.bold {
                html.push_str("font-weight:700;");
            }
            if look.underline {
                html.push_str("text-decoration:underline;");
            }
            if look.size_delta != 0 {
                let pct = 100 + i32::from(look.size_delta) * 10;
                let _ = write!(html, "font-size:{pct}%;");
            }
            if let Some([r, g, b]) = look.color {
                let _ = write!(html, "color:rgb({r},{g},{b});");
            }
            html.push('"');
        }
        html.push('>');
        let mut col_idx = 0usize;
        for cell in &row.cells {
            let span = cell.span.max(1);
            let ac = table.columns.get(col_idx).map_or("al", |c| align_class(c.align));
            if span > 1 {
                let _ = write!(html, "<td class=\"{ac}\" colspan=\"{span}\">");
            } else {
                let _ = write!(html, "<td class=\"{ac}\">");
            }
            write_esc(html, &cell.text);
            html.push_str("</td>");
            col_idx += span;
        }
        if let Some(tl) = &table.timeline {
            html.push_str("<td style=\"padding:1pt 0;\"><div class=\"lane\">");
            for tick in &tl.ticks {
                let _ = write!(html, "<div class=\"lane-tick\" style=\"left:{:.2}%\"></div>", tick.at * 100.0);
            }
            if let Some(bar) = row.bar {
                let left = (bar.from * 100.0).clamp(0.0, 100.0);
                let width = ((bar.to - bar.from) * 100.0).max(0.4);
                if bar.summary {
                    let _ = write!(html, "<div class=\"lane-sum\" style=\"left:{left:.2}%;width:{width:.2}%\"></div>");
                } else {
                    let bg = if bar.critical { "#dc2626" } else { "#2563eb" };
                    let done = bar.progress.clamp(0.0, 100.0);
                    let _ = write!(html, "<div class=\"lane-bar\" style=\"left:{left:.2}%;width:{width:.2}%;background:{bg};\">");
                    if done > 0.0 {
                        let _ = write!(html, "<div class=\"lane-done\" style=\"width:{done:.1}%\"></div>");
                    }
                    html.push_str("</div>");
                }
            }
            html.push_str("</div></td>");
        }
        html.push_str("</tr>");
    };
    for row in head_rows {
        write_row(html, row);
    }
    if omitted > 0 {
        let _ = write!(
            html,
            "<tr><td class=\"ac\" colspan=\"{col_count}\" style=\"color:var(--muted);font-style:italic;\">… {omitted} filas intermedias omitidas en vista previa …</td></tr>"
        );
    }
    for row in tail_rows {
        write_row(html, row);
    }
    html.push_str("</tbody></table>");
    (head_rows.len() + tail_rows.len(), omitted > 0)
}

fn write_curve(html: &mut String, doc: &Document, c: &Curve) {
    let n = c.labels.len();
    if n == 0 {
        return;
    }
    let _ = write!(html, "<div class=\"chart-box\"><p class=\"chart-title\">{}</p><svg viewBox=\"0 0 680 215\" width=\"100%\" style=\"display:block;height:auto;\">", esc(&c.title));
    let axis = 56.0_f64;
    let plot_w = 604.0_f64;
    let top = 16.0_f64;
    let h = 160.0_f64;
    let step = plot_w / n as f64;
    let y_of = |v: f64| top + h - h * v.clamp(0.0, 100.0) / 100.0;

    for pct in [0, 25, 50, 75, 100] {
        let gy = y_of(pct as f64);
        let stroke = if pct == 0 { "#64748b" } else { "#e2e8f0" };
        let _ = write!(html, "<line x1=\"{axis}\" y1=\"{gy:.1}\" x2=\"{:.1}\" y2=\"{gy:.1}\" stroke=\"{stroke}\" stroke-width=\"1\"/>", axis + plot_w);
        let _ = write!(html, "<text x=\"{:.1}\" y=\"{:.1}\" fill=\"#64748b\" font-size=\"9\" text-anchor=\"end\">{pct}%</text>", axis - 6.0, gy + 3.0);
    }
    for (i, &v) in c.bars.iter().take(n).enumerate() {
        let tall = h * v.clamp(0.0, 100.0) / 100.0;
        let _ = write!(
            html,
            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"1.5\" fill=\"#bfdbfe\"/>",
            axis + i as f64 * step + step * 0.2,
            top + h - tall,
            step * 0.6,
            tall
        );
    }
    let mut path = String::new();
    for (i, &v) in c.line.iter().take(n).enumerate() {
        let px = axis + i as f64 * step + step * 0.5;
        let py = y_of(v);
        let cmd = if i == 0 { "M" } else { "L" };
        let _ = write!(path, "{cmd}{px:.1} {py:.1} ");
    }
    let _ = write!(html, "<path d=\"{path}\" fill=\"none\" stroke=\"#2563eb\" stroke-width=\"2\"/>");
    for (i, &v) in c.line.iter().take(n).enumerate() {
        let px = axis + i as f64 * step + step * 0.5;
        let py = y_of(v);
        let _ = write!(html, "<circle cx=\"{px:.1}\" cy=\"{py:.1}\" r=\"3\" fill=\"#2563eb\"/>");
    }
    let every = n.div_ceil(12).max(1);
    for (i, label) in c.labels.iter().enumerate() {
        if i % every == 0 {
            let px = axis + i as f64 * step + step * 0.5;
            let _ = write!(html, "<text x=\"{px:.1}\" y=\"{:.1}\" fill=\"#64748b\" font-size=\"9\" text-anchor=\"middle\">{}</text>", top + h + 14.0, esc(label));
        }
    }
    let _ = write!(
        html,
        "</svg><div style=\"font-size:0.8em;color:var(--muted);margin-top:4px;\"><span style=\"display:inline-block;width:9px;height:7px;background:#bfdbfe;border-radius:1px;margin-right:4px;\"></span>{} &nbsp;&nbsp; <span style=\"display:inline-block;width:12px;height:2px;background:#2563eb;vertical-align:middle;margin-right:4px;\"></span>{}</div></div>",
        esc(&doc.labels.curve[1]),
        esc(&doc.labels.curve[2])
    );
}
