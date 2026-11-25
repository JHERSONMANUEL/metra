// Metra's printed report: lays out a `Document` (document.rs), given as /data.json. Every text
// comes in as data, never as markup, so a name cannot break the page.
//
// Sizes follow the page setup: text sizes are relative to the body text (`setup.text`, already
// at the content's scale) and every other measure of what is drawn goes through `u`, the scale.
// The sheet and its margins are the only fixed measures.
//
// The look: no boxes. Tables are rows on hairlines, with one firm rule under the header and
// above a total; no vertical lines. Colour is kept for the levels of a budget, as `data.levels`
// says (the app's sheet look: a colour or none, bold or not, per level).

#let data = json("/data.json")
#let setup = data.page
#let style = data.at("style", default: (font: "Liberation Sans", theme: "modern", gridlines: false, page_numbers: true, footer_note: ""))
#let classic = style.theme == "classic"
#let compact = style.theme == "compact"
#let m = setup.margins
#let u(length) = length * setup.scale

#let ink = if classic { luma(18) } else { rgb("#18181b") }
#let soft = if classic { luma(90) } else { rgb("#64748b") }
#let accent = if classic { ink } else { rgb("#2563eb") }
#let hair = 0.4pt + if classic { luma(195) } else { rgb("#e4e4e7") }
#let firm = 0.8pt + ink
#let band = if classic { luma(242) } else { rgb("#f8fafc") }
#let aligns = (left: left, center: center, right: right)

#set document(title: data.title)
// A language Typst does not take (not two or three letters) falls back to Spanish, as `Labels` does.
#let lang = if data.labels.lang.len() in (2, 3) and data.labels.lang.match(regex("^[a-z]+$")) != none { data.labels.lang } else { "es" }
#let body-font = if style.font != "" { (style.font, "Liberation Sans") } else { "Liberation Sans" }
#set text(font: body-font, size: setup.text * 1pt, lang: lang, fill: ink)
#set par(leading: if compact { 0.42em } else { 0.5em }, spacing: if compact { 0.5em } else { 0.65em })
#let pagefooter = context {
  if style.page_numbers or style.footer_note != "" {
    set text(0.83em, fill: soft)
    stack(
      spacing: u(4pt),
      line(length: 100%, stroke: hair),
      grid(
        columns: (1fr, auto),
        column-gutter: u(8pt),
        style.footer_note,
        if style.page_numbers [#data.labels.page #counter(page).display() #data.labels.of #counter(page).final().first()],
      ),
    )
  }
}
// The running header of the pages a part goes on to: the report and the project on one line
// (cut, not wrapped, when the project's name is long), in the top margin. The page a part starts on has the whole heading instead (`<part-start>`).
#let pageheader = context {
  let starts = query(<part-start>).map(mark => mark.location().page())
  if not starts.contains(here().page()) {
    set text(0.83em, fill: soft)
    stack(
      spacing: u(4pt),
      grid(columns: (auto, 1fr), column-gutter: u(12pt), text(weight: "bold", data.title), box(width: 100%, height: 1.2em, clip: true, data.project)),
      line(length: 100%, stroke: hair),
    )
  }
}
#set page(
  fill: white,
  width: setup.width * 1mm,
  height: setup.height * 1mm,
  margin: (top: m.at(0) * 1mm, right: m.at(1) * 1mm, bottom: m.at(2) * 1mm, left: m.at(3) * 1mm),
  header: pageheader,
  footer: pagefooter,
)

// The heading: the report's name over a clean accent rule, then project metadata in a soft card.
#let heading = {
  [#metadata(none) <part-start>]
  block(below: u(4pt), text(1.55em, weight: "bold", fill: ink, data.title))
  block(above: 0pt, below: u(8pt), line(length: 100%, stroke: 1.5pt + accent))
  if data.head.len() > 0 {
    block(above: 0pt, below: u(12pt), width: 100%, fill: band, radius: u(3pt), stroke: hair, inset: (x: u(8pt), y: u(6pt)), grid(
      columns: (auto, 1fr),
      column-gutter: u(12pt),
      row-gutter: u(4pt),
      ..data.head.map(((label, value)) => (text(0.83em, weight: "bold", fill: soft, label), value)).flatten(),
    ))
  }
}

// The look of each row style (`data.levels`: a colour or none, bold or not), worked out once
// for the whole document: a long budget has tens of thousands of cells and ten styles.
#let looks = data.levels.pairs().map(((style, look)) => (style, (
  fill: if look.color == none { ink } else { rgb(..look.color) },
  weight: if look.bold { "bold" } else { "regular" },
))).to-dict()

// A text as the look of its row style says.
#let styled(style, body) = text(..looks.at(style), body)

// A line above a table: label, value and text (an ACU's partida).
#let intro(lines) = if lines.len() > 0 {
  grid(
    columns: (auto, auto, 1fr),
    column-gutter: u(8pt),
    row-gutter: u(3pt),
    ..lines.map(l => (text(fill: soft, weight: "bold", l.label), l.value, styled(l.style, l.text))).flatten(),
  )
  v(u(3pt))
}

// A row's part of a timeline (the Gantt): the month lines and its bar, in the app's colours
// (its light theme): a partida blue (red on the ruta crítica) with its avance shaded darker, a
// title a thin slate band. Shares of the lane's width place them.
#let bar-color = rgb("#2563eb")
#let critical-color = rgb("#dc2626")
#let summary-color = rgb("#64748b")
#let done-shade = rgb(24, 24, 27, 77)
#let lane-height = u(8pt)
#let render-lane(lane, bar) = box(width: 100%, height: lane-height, {
  for tick in lane.ticks {
    place(top + left, dx: tick.at * 100%, line(angle: 90deg, length: lane-height, stroke: hair))
  }
  if bar != none {
    let width = calc.max(bar.to - bar.from, 0.004) * 100%
    if bar.summary {
      place(horizon + left, dx: bar.from * 100%, rect(width: width, height: u(4pt), radius: u(1pt), fill: summary-color, stroke: 0.5pt + ink))
    } else {
      let height = u(6pt)
      let done = calc.min(bar.progress, 100) / 100
      place(horizon + left, dx: bar.from * 100%, box(width: width, height: height, radius: u(1.6pt), clip: true, fill: if bar.critical { critical-color } else { bar-color }, {
        if done > 0 { place(top + left, rect(width: done * 100%, height: height, fill: done-shade, stroke: none)) }
      }))
    }
  }
})

// The timeline's heading: each labelled month at its place.
#let render-lane-head(lane) = box(width: 100%, height: 1.1em, {
  for tick in lane.ticks {
    if tick.label != "" {
      place(top + left, dx: tick.at * 100%, text(0.8em, weight: "bold", fill: soft, tick.label))
    }
  }
})

#let render-table(t) = {
  let lane = t.timeline
  // With a timeline the columns keep the size they have on an A4 across at this text size (no
  // wider) and the bars take the rest: a larger sheet gives the Gantt the room, not the texts.
  let widths = if lane == none {
    t.columns.map(c => if c.width == none { 1fr } else { c.width * 1% })
  } else {
    let sheet = calc.min(277 * setup.text / 9, setup.width - m.at(1) - m.at(3)) * 1mm
    let given = t.columns.filter(c => c.width != none).map(c => c.width).sum(default: 0)
    let rest = calc.max(100 - lane.width - given, 10)
    t.columns.map(c => (if c.width == none { rest } else { c.width }) / 100 * sheet) + (1fr,)
  }
  // The totals at the end go in the footer: kept together, never one of them alone on a page.
  let ending = t.rows.len()
  while ending > 0 and t.rows.at(ending - 1).style == "total" { ending -= 1 }
  let cells(rows) = {
    let out = ()
    for row in rows {
      let style = row.style
      let total = style == "total"
      if total { out.push(table.hline(stroke: firm)) }
      let look = looks.at(style)
      for cell in row.cells {
        out.push(table.cell(colspan: cell.span, fill: if total { band }, text(..look, cell.text)))
      }
      if lane != none { out.push(table.cell(inset: (x: 0pt, y: u(3.6pt)), render-lane(lane, row.bar))) }
    }
    out
  }
  let body = cells(t.rows.slice(0, ending))
  if ending < t.rows.len() { body.push(table.footer(repeat: false, ..cells(t.rows.slice(ending)))) }
  let heads = t.columns.map(c => align(center, text(0.88em, weight: "bold", fill: soft, c.label)))
  if lane != none { heads.push(table.cell(inset: (x: 0pt, y: u(3.6pt)), render-lane-head(lane))) }
  let grid = table(
    columns: widths,
    align: (x, y) => (if x < t.columns.len() { aligns.at(t.columns.at(x).align) } else { left }) + horizon,
    inset: (x: if compact { u(3.8pt) } else { u(5pt) }, y: if compact { u(2.2pt) } else { u(3.6pt) }),
    // Rows on hairlines; the header between two firm rules. Optional vertical gridlines.
    stroke: (x, y) => (
      top: if y == 0 { firm },
      bottom: if y == 0 { firm } else { hair },
      left: if style.gridlines and x > 0 { hair },
    ),
    fill: (x, y) => if y == 0 { band },
    table.header(..heads),
    ..body,
  )
  block(breakable: not t.together, width: 100%, below: u(14pt), {
    intro(t.intro)
    grid
  })
}

#set table.cell(breakable: false)

// A chart of shares by period (the curva S): a grey bar per period and the accumulated as a
// line with its points, on one axis from 0 to 100 %. Labels thin out when the periods crowd.
#let render-curve(c) = block(above: u(14pt), below: u(14pt), breakable: false, width: 100%, {
  block(below: u(8pt), sticky: true, text(1.1em, weight: "bold", c.title))
  let n = c.labels.len()
  let high = u(150pt)
  let axis = u(30pt)
  let clamp(v) = calc.min(calc.max(v, 0), 100)
  layout(size => {
    let w = size.width - axis
    let step = w / n
    let y(v) = high - high * clamp(v) / 100
    let marks = ()
    for g in (0, 25, 50, 75, 100) {
      marks.push(place(top + left, dx: axis, dy: y(g), line(length: w, stroke: hair)))
      marks.push(place(top + left, dy: y(g) - 0.45em, box(width: axis - u(5pt), align(right, text(0.75em, fill: soft, str(g) + " %")))))
    }
    for (i, v) in c.bars.enumerate() {
      let tall = high * clamp(v) / 100
      marks.push(place(top + left, dx: axis + step * i + step * 0.2, dy: high - tall, rect(width: step * 0.6, height: tall, radius: (top: u(1.2pt)), fill: rgb("#bfdbfe"), stroke: none)))
    }
    let points = c.line.enumerate().map(((i, v)) => (axis + step * i + step / 2, y(v)))
    for k in range(1, points.len()) {
      marks.push(place(top + left, line(start: points.at(k - 1), end: points.at(k), stroke: u(1.4pt) + accent)))
    }
    let dot = u(2pt)
    for p in points {
      marks.push(place(top + left, dx: p.at(0) - dot, dy: p.at(1) - dot, circle(radius: dot, fill: accent, stroke: none)))
    }
    let every = calc.max(1, calc.ceil(n / 12))
    for (i, label) in c.labels.enumerate() {
      if calc.rem(i, every) == 0 {
        marks.push(place(top + left, dx: axis + step * i, dy: high + u(4pt), box(width: step * every, align(center, text(0.72em, fill: soft, label)))))
      }
    }
    box(width: size.width, height: high + u(18pt), marks.join())
  })
  block(above: u(6pt), text(0.8em, fill: soft, {
    box(rect(width: u(8pt), height: u(6pt), radius: u(1pt), fill: rgb("#bfdbfe"), stroke: none))
    [ % del periodo #h(u(14pt))]
    box(line(length: u(12pt), stroke: u(1.4pt) + accent), baseline: -0.3em)
    [ % acumulado]
  }))
})

#let render-block(b) = {
  if b.kind == "table" {
    render-table(b)
  } else if b.kind == "words" {
    block(above: u(6pt), strong(b.text))
  } else if b.kind == "heading" {
    block(above: u(14pt), below: u(8pt), width: 100%, sticky: true, align(center, text(size: 1.2em, strong(b.text))))
  } else if b.kind == "mono" {
    block(above: u(8pt), text(font: "Liberation Mono", b.lines.map(l => [#l]).join(linebreak())))
  } else if b.kind == "note" {
    par(text(fill: soft, b.text))
  } else if b.kind == "curve" {
    render-curve(b)
  }
}

// The blocks split where a page block says so: each part is laid out on its own pages, with the
// page of that part (`page` blocks carry it; the first part keeps the document's page).
#let parts = data.blocks.fold(((data.page, ()),), (parts, b) => {
  if b.kind == "page" {
    parts + ((b.page, ()),)
  } else {
    let last = parts.last()
    parts.slice(0, -1) + ((last.at(0), last.at(1) + (b,)),)
  }
})

#for (index, part) in parts.enumerate() {
  let (sheet, blocks) = part
  if index == 0 or blocks.len() > 0 {
    page(
      width: sheet.width * 1mm,
      height: sheet.height * 1mm,
      margin: (top: sheet.margins.at(0) * 1mm, right: sheet.margins.at(1) * 1mm, bottom: sheet.margins.at(2) * 1mm, left: sheet.margins.at(3) * 1mm),
      fill: white,
      header: pageheader,
      footer: pagefooter,
    )[
      #heading
      #for b in blocks { render-block(b) }
    ]
  }
}

