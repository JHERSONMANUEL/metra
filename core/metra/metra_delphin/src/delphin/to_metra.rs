//! Delphin's rows (`read::Source`) as a Metra `ProjectFile`, with what could not be carried and
//! why. Costs are not copied: Metra computes them from prices, quantities, crews, yields and
//! metrados, so only those are carried (`verify` compares the result with Delphin's).
//!
//! - Titles and partidas: Delphin's tree (`titulo` and the `costo_unitario` rows others hang
//!   from), coded `01`, `01.02`… in Delphin's order.
//! - Metrado: one row per partida, named as the partida in lower case, holding its total.
//! - Analyses: inputs, crews, yields, waste and subpartidas (Delphin's copy under the row).
//! - Cronograma: working week and holidays of the project's calendar, each partida's days,
//!   avance and predecesoras; a partida without predecesoras keeps Delphin's start as its
//!   «no empezar antes de», so the dates come out as Delphin's.

use std::collections::VecDeque;

use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};

use metra_backup::metra_files::{AcuInfo, FooterInfo, FormulaInfo, InputInfo, ItemInfo, LinkInfo, MeasureInfo, ProjectFile, ProjectInfo, ScheduleInfo, SubInfo, SubitemInfo, TaskInfo};

use super::read::{Component, Cost, Source, Subtotal, Title};
use crate::costos::PERCENT_OF_LABOR;
use crate::fechas::{self, Calendar, days, iso_date};

/// Codes run 01 to 99 in every level.
const LEVEL_MAX: usize = 99;
/// Metra's alias of the direct cost, and Delphin's variable for it.
const DIRECT_COST: &str = "CD";
const DELPHIN_DIRECT_COST: &str = "costo_directo";
/// The longest pie alias Metra takes.
const ALIAS_MAX: usize = 12;
/// Monday to Friday (bit 0 Monday … bit 6 Sunday).
const WEEKDAYS: u8 = 0b001_1111;

/// What was converted and what was not.
#[derive(Debug, Default)]
pub struct Report {
    /// What the file holds (checked again on the bytes written).
    pub file: Counts,
    /// Rows not converted, each with its reason.
    pub skipped: Vec<String>,
    /// Delphin's unit cost of each converted partida with an analysis: (code, name, cost).
    pub delphin_costs: Vec<(String, String, f64)>,
    /// Partidas whose finish in Metra will not be Delphin's: (code, name, Delphin, Metra).
    pub finishes: Vec<(String, String, String, String)>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub titles: usize,
    pub items: usize,
    pub inputs: usize,
    pub acus: usize,
    pub subs: usize,
    pub subitems: usize,
    pub footer: usize,
    pub tasks: usize,
    pub links: usize,
}

impl Counts {
    pub fn of(file: &ProjectFile) -> Self {
        let tasks = file.schedule.as_ref().map(|s| s.tasks.as_slice()).unwrap_or_default();
        Self {
            titles: file.items.iter().filter(|i| i.title).count(),
            items: file.items.iter().filter(|i| !i.title).count(),
            inputs: file.inputs.len(),
            acus: file.acus.len(),
            subs: file.subs.len(),
            subitems: file.subitems.len(),
            footer: file.footer.len(),
            tasks: tasks.len(),
            links: tasks.iter().map(|t| t.links.len()).sum(),
        }
    }
}

/// A node of the sheet: a title or a partida.
#[derive(Clone, Copy)]
enum Node<'a> {
    Title(&'a Title),
    /// A `costo_unitario` other rows hang from: a title.
    Group(&'a Cost),
    Item(&'a Cost),
}

/// Who an analysis belongs to, as the file names it.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Owner {
    name: String,
    subitem: bool,
}

/// Where an analysis's rows are read from.
enum Rows<'a> {
    /// The subtotals of a `costo_unitario`.
    Cost(&'a str),
    /// The subtotals hanging from a composition row.
    Nested(&'a str),
}

pub fn convert(source: &Source) -> (ProjectFile, Report) {
    let mut report = Report::default();
    let budget_id = source.budget.id.as_str();

    // The sheet: titles and the presupuesto's partidas, as a tree.
    let titles: HashMap<&str, &Title> = source.titles.iter().map(|t| (t.id.as_str(), t)).collect();
    let sheet: Vec<&Cost> = source.costs.iter().filter(|c| c.budget.as_deref() == Some(budget_id) && c.number.is_some()).collect();
    let mut children: HashMap<Option<&str>, Vec<Node>> = HashMap::default();
    for title in &source.titles {
        // A parent that is not in the presupuesto leaves it at the first level.
        let parent = title.parent.as_deref().filter(|p| titles.contains_key(p));
        children.entry(parent).or_default().push(Node::Title(title));
    }
    // Delphin keeps titles as `costo_unitario` rows too: the ones others hang from (`id_costopadre`).
    let sheet_ids: HashSet<&str> = sheet.iter().map(|c| c.id.as_str()).collect();
    let groups: HashSet<&str> = sheet.iter().filter_map(|c| c.parent.as_deref()).filter(|p| sheet_ids.contains(p)).collect();
    for cost in &sheet {
        let parent = cost.title.as_deref().filter(|p| titles.contains_key(p)).or_else(|| cost.parent.as_deref().filter(|p| sheet_ids.contains(p)));
        let node = if groups.contains(cost.id.as_str()) { Node::Group(cost) } else { Node::Item(cost) };
        children.entry(parent).or_default().push(node);
    }
    for nodes in children.values_mut() {
        nodes.sort_by(|a, b| {
            let (la, pa) = order_key(a);
            let (lb, pb) = order_key(b);
            la.total_cmp(&lb).then_with(|| pa.total_cmp(&pb))
        });
    }
    let mut items = Vec::new();
    let mut code_of: HashMap<&str, String> = HashMap::default();
    place(&children, None, "", &mut items, &mut code_of, &mut report);

    // The analyses, from the partidas of the sheet to the subpartidas they use.
    let costs: HashMap<&str, &Cost> = source.costs.iter().map(|c| (c.id.as_str(), c)).collect();
    let mut by_cost: HashMap<&str, Vec<&Subtotal>> = HashMap::default();
    let mut by_parent: HashMap<&str, Vec<&Subtotal>> = HashMap::default();
    for subtotal in &source.subtotals {
        if let Some(parent) = subtotal.parent.as_deref() {
            by_parent.entry(parent).or_default().push(subtotal);
        } else if let Some(cost) = subtotal.cost.as_deref() {
            by_cost.entry(cost).or_default().push(subtotal);
        }
    }
    let mut by_subtotal: HashMap<&str, Vec<&Component>> = HashMap::default();
    for component in &source.components {
        by_subtotal.entry(component.subtotal.as_str()).or_default().push(component);
    }
    for rows in by_subtotal.values_mut() {
        rows.sort_by(|a, b| a.position.total_cmp(&b.position));
    }

    let mut inputs = Inputs::default();
    let mut subitems: Vec<SubitemInfo> = Vec::new();
    let mut subitem_names: HashSet<String> = HashSet::default();
    // A subpartida's name by where it comes from: a `costo_unitario` (its id, no rows), or the
    // analysis Delphin copied under a composition row (its `id_costoauxiliar` or name, and its
    // rows: equal copies are one subpartida, an edited one another).
    let mut subitem_of: HashMap<(&str, Option<String>), String> = HashMap::default();
    let mut acus: Vec<AcuInfo> = Vec::new();
    let mut subs: Vec<SubInfo> = Vec::new();
    let mut queue: VecDeque<(Owner, Rows)> = VecDeque::new();
    for cost in &sheet {
        if let Some(code) = code_of.get(cost.id.as_str()) {
            queue.push_back((Owner { name: code.clone(), subitem: false }, Rows::Cost(cost.id.as_str())));
            if by_cost.contains_key(cost.id.as_str()) {
                report.delphin_costs.push((code.clone(), cost.name.clone(), cost.unit_cost.unwrap_or(0.)));
            }
        }
    }
    while let Some((owner, rows)) = queue.pop_front() {
        let subtotals = match rows {
            Rows::Cost(id) => by_cost.get(id),
            Rows::Nested(id) => by_parent.get(id),
        };
        let mut seen_inputs: HashMap<String, usize> = HashMap::default();
        let mut seen_subs: HashMap<Owner, usize> = HashMap::default();
        for subtotal in subtotals.into_iter().flatten() {
            let type_name = subtotal.kind.as_deref().and_then(|k| source.cost_types.get(k)).map(String::as_str).unwrap_or("");
            let kind = kind_of(type_name);
            for component in by_subtotal.get(subtotal.id.as_str()).into_iter().flatten() {
                let row_name = || format!("{} / «{}»", owner_label(&owner), component.name);
                let Some(kind) = kind else {
                    report.skipped.push(format!("{}: tipo de costo «{type_name}» desconocido", row_name()));
                    continue;
                };
                if kind == "subitem" || component.auxiliary.is_some() || component.nested {
                    let aux = component.auxiliary.as_deref();
                    let target = if let Some(code) = aux.and_then(|aux| code_of.get(aux)) {
                        Some(Owner { name: code.clone(), subitem: false })
                    } else if let Some(copy) = by_parent.get(component.id.as_str()) {
                        let key = (aux.unwrap_or(component.name.as_str()), Some(rows_signature(component, copy, &by_subtotal)));
                        let name = subitem_of.get(&key).cloned().unwrap_or_else(|| {
                            let name = unique(&mut subitem_names, &component.name);
                            subitems.push(SubitemInfo {
                                name: name.clone(),
                                unit: unit_name(source, component.unit.as_deref()),
                                productivity: productivity_of(component.productivity),
                                hours: hours_of(component.hours),
                                specs: String::new(),
                            });
                            subitem_of.insert(key, name.clone());
                            queue.push_back((Owner { name: name.clone(), subitem: true }, Rows::Nested(component.id.as_str())));
                            name
                        });
                        Some(Owner { name, subitem: true })
                    } else if let Some((aux, cost)) = aux.and_then(|aux| Some((aux, *costs.get(aux)?))) {
                        let name = subitem_of.get(&(aux, None)).cloned().unwrap_or_else(|| {
                            let name = unique(&mut subitem_names, &cost.name);
                            subitems.push(SubitemInfo {
                                name: name.clone(),
                                unit: unit_name(source, cost.unit.as_deref()),
                                productivity: productivity_of(cost.productivity),
                                hours: hours_of(cost.hours),
                                specs: specs_of(cost, &mut report),
                            });
                            subitem_of.insert((aux, None), name.clone());
                            queue.push_back((Owner { name: name.clone(), subitem: true }, Rows::Cost(aux)));
                            name
                        });
                        Some(Owner { name, subitem: true })
                    } else {
                        None
                    };
                    let Some(target) = target else {
                        report.skipped.push(format!("{}: subpartida sin análisis en la base (parcial {:.2})", row_name(), component.partial.unwrap_or(0.)));
                        continue;
                    };
                    let quantity = component.quantity.unwrap_or(0.);
                    if let Some(&at) = seen_subs.get(&target) {
                        subs[at].quantity += quantity;
                        continue;
                    }
                    seen_subs.insert(target.clone(), subs.len());
                    subs.push(SubInfo { item: owner.name.clone(), subitem: owner.subitem, sub: target.name, sub_is_subitem: target.subitem, quantity, waste: component.waste.unwrap_or(0.) });
                    continue;
                }
                let unit = component.unit.as_deref().and_then(|u| source.units.get(u));
                let unit_text = unit.map(|u| metra_unit(&u.name)).unwrap_or_default();
                let percent = unit.is_some_and(|u| u.kind.as_deref() == Some("P")) || unit_text.starts_with('%');
                let of_labor = unit_text == PERCENT_OF_LABOR || unit.is_some_and(|u| u.over.as_deref().and_then(|t| source.cost_types.get(t)).is_some_and(|t| kind_of(t) == Some("labor")));
                if percent && !of_labor {
                    report
                        .skipped
                        .push(format!("{}: unidad «{unit_text}» (porcentaje que no es de mano de obra); Metra solo calcula %mo (parcial en Delphin {:.2})", row_name(), component.partial.unwrap_or(0.)));
                    continue;
                }
                let unit_text = if percent { PERCENT_OF_LABOR.to_owned() } else { unit_text };
                // A percent of labor has no price of its own: Metra works it out from each partida's
                // labor, so every analysis shares one input (Delphin stores its amount per analysis).
                let price = if percent { 0. } else { component.price.unwrap_or(0.) };
                let name = inputs.name_of(&component.name, &unit_text, kind, price, component.class.as_deref());
                let crew = component.crew.filter(|c| *c > 0. && !percent && matches!(kind, "labor" | "equipment")).unwrap_or(0.);
                let quantity = component.quantity.unwrap_or(0.);
                let waste = component.waste.unwrap_or(0.);
                if let Some(&at) = seen_inputs.get(&name) {
                    let row: &mut AcuInfo = &mut acus[at];
                    if (row.crew > 0.) == (crew > 0.) && row.waste == waste {
                        row.crew += crew;
                        row.quantity += quantity;
                    } else {
                        report.skipped.push(format!(
                            "{}: el insumo se repite en el análisis con otra cuadrilla o desperdicio; Metra admite una fila por insumo (parcial {:.2})",
                            row_name(),
                            component.partial.unwrap_or(0.)
                        ));
                    }
                    continue;
                }
                seen_inputs.insert(name.clone(), acus.len());
                acus.push(AcuInfo { item: owner.name.clone(), subitem: owner.subitem, input: name, quantity, crew, waste });
            }
        }
    }

    // Partidas: yields, specs and the metrado, one row with the total.
    let by_code: HashMap<&str, &Cost> = sheet.iter().filter_map(|c| Some((code_of.get(c.id.as_str())?.as_str(), *c))).collect();
    for item in items.iter_mut().filter(|item| !item.title) {
        let Some(cost) = by_code.get(item.code.as_str()) else { continue };
        item.unit = unit_name(source, cost.unit.as_deref());
        item.productivity = productivity_of(cost.productivity);
        item.hours = hours_of(cost.hours);
        item.specs = specs_of(cost, &mut report);
        item.quantities = measure_of(cost);
    }

    let schedule = schedule_of(source, &sheet, &code_of, &mut report);
    let footer = footer_of(source, &mut report);
    let project = project_of(source, &mut report);
    let formula = formula_of(source);
    for (table, rows, why) in &source.skipped {
        report.skipped.push(format!("{table}: {rows} filas no convertidas ({why})"));
    }
    for (what, value) in &source.budget.others {
        report.skipped.push(format!("presupuesto: {what} = {value} sin línea en el pie de Metra"));
    }

    let file =
        ProjectFile { app: format!("metra_conversiones {}", env!("CARGO_PKG_VERSION")), project, formula, inputs: inputs.list, items, subitems, acus, subs, overheads: Vec::new(), footer, schedule };
    report.file = Counts::of(&file);
    (file, report)
}

/// Codes 01, 02… in each level, depth first: the order Metra sorts them in.
fn place<'a>(children: &HashMap<Option<&'a str>, Vec<Node<'a>>>, parent: Option<&'a str>, prefix: &str, items: &mut Vec<ItemInfo>, code_of: &mut HashMap<&'a str, String>, report: &mut Report) {
    let Some(nodes) = children.get(&parent) else { return };
    for (at, node) in nodes.iter().enumerate() {
        let name = match node {
            Node::Title(t) => &t.name,
            Node::Group(c) | Node::Item(c) => &c.name,
        };
        if at >= LEVEL_MAX {
            report.skipped.push(format!("«{name}» y lo que contiene: el nivel ya tiene {LEVEL_MAX} filas, el máximo de Metra"));
            continue;
        }
        let code = if prefix.is_empty() { format!("{:02}", at + 1) } else { format!("{prefix}.{:02}", at + 1) };
        match node {
            Node::Title(Title { id, name, .. }) | Node::Group(Cost { id, name, .. }) => {
                items.push(ItemInfo { code: code.clone(), name: name.clone(), title: true, productivity: 1., hours: 8., ..Default::default() });
                place(children, Some(id.as_str()), &code, items, code_of, report);
            }
            Node::Item(c) => {
                items.push(ItemInfo { code: code.clone(), name: c.name.clone(), ..Default::default() });
                code_of.insert(c.id.as_str(), code);
            }
        }
    }
}

/// A node's place among its siblings: its last number in Delphin, then its position.
fn order_key(node: &Node) -> (f64, f64) {
    let (number, position) = match node {
        Node::Title(t) => (t.number.as_deref(), t.position),
        Node::Group(c) | Node::Item(c) => (c.number.as_deref(), c.position),
    };
    let last = number
        .and_then(|n| n.rsplit('.').next())
        .and_then(|n| n.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(f64::MAX);
    (last, if position.is_finite() { position } else { f64::MAX })
}

/// Metra's input type for Delphin's cost type name.
pub fn kind_of(type_name: &str) -> Option<&'static str> {
    let name = type_name.to_uppercase();
    if name.contains("MANO") {
        Some("labor")
    } else if name.contains("MATERIAL") {
        Some("material")
    } else if name.contains("EQUIPO") {
        Some("equipment")
    } else if name.contains("PARTIDA") {
        Some("subitem")
    } else if name.contains("CONTRAT") {
        Some("subcontract")
    } else {
        None
    }
}

fn owner_label(owner: &Owner) -> String {
    if owner.subitem { format!("subpartida «{}»", owner.name) } else { format!("partida {}", owner.name) }
}

fn productivity_of(value: Option<f64>) -> f64 {
    value.filter(|v| *v > 0.).unwrap_or(1.)
}

fn hours_of(value: Option<f64>) -> f64 {
    value.filter(|v| *v > 0.).unwrap_or(8.)
}

fn unit_name(source: &Source, id: Option<&str>) -> String {
    id.and_then(|u| source.units.get(u)).map(|u| metra_unit(&u.name)).unwrap_or_default()
}

/// A unit as Metra keeps it: trimmed and in lower case (`HM` and `hm` are one unit there), so
/// inputs that differ only in its case are one input here too.
fn metra_unit(name: &str) -> String {
    name.trim().to_lowercase()
}

/// The specs as plain text; Delphin's RTF ones stay out (Metra keeps plain text).
fn specs_of(cost: &Cost, report: &mut Report) -> String {
    match cost.specs.as_deref() {
        Some(text) if text.starts_with("{\\rtf") => {
            report.skipped.push(format!("«{}»: especificaciones en RTF, Metra guarda texto simple", cost.name));
            String::new()
        }
        Some(text) => text.to_owned(),
        None => String::new(),
    }
}

/// The metrado: one row described by the partida's name in lower case, as every import writes
/// it, with the total as its count.
fn measure_of(cost: &Cost) -> Vec<MeasureInfo> {
    let quantity = cost.quantity.unwrap_or(0.);
    if quantity == 0. {
        return Vec::new();
    }
    vec![MeasureInfo { description: cost.name.trim().to_lowercase(), times: 1., count: quantity, ..Default::default() }]
}

/// A name not taken yet: `name`, else `name (2)`, `name (3)`… Taken compares Metra's catalog key
/// (trimmed, lower case): Metra keeps one input per key in a project and names it as its catalog
/// does, so `Arena` and `ARENA` would be one there.
fn unique(taken: &mut HashSet<String>, name: &str) -> String {
    let name = name.trim();
    let mut candidate = name.to_owned();
    let mut n = 1;
    while !taken.insert(candidate.to_lowercase()) {
        n += 1;
        candidate = format!("{name} ({n})");
    }
    candidate
}

/// What makes two copies of a subpartida's analysis the same: the row's yield and unit, and
/// every row of the copy (type, name, unit, amounts, price, waste), in a fixed order.
fn rows_signature(row: &Component, copy: &[&Subtotal], by_subtotal: &HashMap<&str, Vec<&Component>>) -> String {
    let mut parts: Vec<String> = copy
        .iter()
        .flat_map(|subtotal| {
            by_subtotal
                .get(subtotal.id.as_str())
                .into_iter()
                .flatten()
                .map(|c| format!("{:?}|{}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}", subtotal.kind, c.name, c.unit, c.quantity, c.crew, c.price, c.waste, c.auxiliary))
        })
        .collect();
    parts.sort_unstable();
    format!("{:?}|{:?}|{:?}|{}", row.unit, row.productivity, row.hours, parts.join(";"))
}

/// The project's inputs: one per name, so a name Delphin uses with another unit, type or price
/// becomes `name (2)` and every analysis keeps its own price.
#[derive(Default)]
struct Inputs {
    list: Vec<InputInfo>,
    by_key: HashMap<(String, String, &'static str, i64), usize>,
    names: HashSet<String>,
}

impl Inputs {
    fn name_of(&mut self, name: &str, unit: &str, kind: &'static str, price: f64, class: Option<&str>) -> String {
        let key = (name.trim().to_lowercase(), unit.trim().to_lowercase(), kind, (price * 10_000.).round() as i64);
        if let Some(&at) = self.by_key.get(&key) {
            let input = &mut self.list[at];
            if input.index.is_none() {
                input.index = index_of(class);
            }
            return input.name.clone();
        }
        let candidate = unique(&mut self.names, name);
        self.by_key.insert(key, self.list.len());
        self.list.push(InputInfo { name: candidate.clone(), unit: unit.to_owned(), kind: kind.to_owned(), price, index: index_of(class) });
        candidate
    }
}

/// Delphin's `codigo_clase` as Metra's unified index: the INEI code, two digits.
fn index_of(class: Option<&str>) -> Option<String> {
    let number: u32 = class?.trim().parse().ok().filter(|n| (1..=99).contains(n))?;
    Some(format!("{number:02}"))
}

/// Metra's kind of predecesora for Delphin's `tipo`: its words (FC, CC, FF, CF and the English
/// FS, SS, FF, SF) or Microsoft Project's numbers (0 FF, 1 FS, 2 SF, 3 SS), which Delphin
/// exchanges with Project; none is fin-comienzo.
pub fn link_kind(kind: Option<&str>) -> Option<&'static str> {
    match kind.map(|k| k.trim().to_uppercase()).as_deref() {
        None | Some("") | Some("1") | Some("FC") | Some("FS") => Some("fs"),
        Some("3") | Some("CC") | Some("SS") => Some("ss"),
        Some("0") | Some("FF") => Some("ff"),
        Some("2") | Some("CF") | Some("SF") => Some("sf"),
        Some(_) => None,
    }
}

/// Delphin's `tipo` for Metra's kind (Microsoft Project's numbers, as `link_kind` reads them).
#[cfg(test)]
pub fn delphin_link_kind(kind: &str) -> i64 {
    match kind {
        "ff" => 0,
        "sf" => 2,
        "ss" => 3,
        _ => 1,
    }
}

/// The cronograma: the project's working week and holidays, and for each partida its days,
/// avance and predecesoras. A partida without predecesoras keeps Delphin's start as its
/// «no empezar antes de». Each finish Metra will compute is compared with Delphin's.
fn schedule_of(source: &Source, sheet: &[&Cost], code_of: &HashMap<&str, String>, report: &mut Report) -> Option<ScheduleInfo> {
    let week = WEEKDAYS | if source.project.saturday { 1 << 5 } else { 0 } | if source.project.sunday { 1 << 6 } else { 0 };
    let mut links: HashMap<&str, Vec<LinkInfo>> = HashMap::default();
    for link in &source.links {
        let (Some(from), Some(to)) = (code_of.get(link.from.as_str()), code_of.get(link.to.as_str())) else {
            report.skipped.push("predecesora entre títulos o con una partida que no está en el presupuesto: Metra enlaza partidas".to_owned());
            continue;
        };
        let Some(kind) = link_kind(link.kind.as_deref()) else {
            report.skipped.push(format!("predecesora de {to}: tipo «{}» desconocido", link.kind.as_deref().unwrap_or_default()));
            continue;
        };
        links.entry(link.to.as_str()).or_default().push(LinkInfo { from: from.clone(), kind: kind.to_owned(), lag: link.lag.round() as i32, calendar: false });
    }
    let holidays = holidays_of(source, sheet);
    let calendar = Calendar::new(week, &holidays);
    let mut tasks = Vec::new();
    for cost in sheet {
        let Some(code) = code_of.get(cost.id.as_str()) else { continue };
        let links = links.remove(cost.id.as_str()).unwrap_or_default();
        let start = cost.start.as_deref().and_then(iso_date);
        let finish = cost.finish.as_deref().and_then(iso_date);
        let days = if cost.milestone { Some(0) } else { cost.duration.filter(|d| *d >= 0.).map(|d| d.round() as u32).or_else(|| Some(calendar.length(start.as_deref()?, finish.as_deref()?))) };
        if days.is_none() && start.is_none() && links.is_empty() && cost.progress.is_none() {
            continue;
        }
        if let (Some(start), Some(finish), Some(days), true) = (&start, &finish, days, links.is_empty()) {
            let metra = calendar.finish(start, days);
            if &metra != finish {
                report.finishes.push((code.clone(), cost.name.clone(), finish.clone(), metra));
            }
        }
        let start = if links.is_empty() { start } else { None };
        tasks.push(TaskInfo { item: code.clone(), days, crews: None, links, start, progress: cost.progress.unwrap_or(0.).clamp(0., 100.) });
    }
    if tasks.is_empty() {
        return None;
    }
    tasks.sort_unstable_by(|a, b| a.item.cmp(&b.item));
    Some(ScheduleInfo { week, holidays, tasks, workers_limit: None, machines_limit: None, crews_limit: None, workers_least: None })
}

/// The holidays of the project's calendar between its first and last dates: the ranges as
/// they are, the yearly ones (a day of a month) in every year of the span.
fn holidays_of(source: &Source, sheet: &[&Cost]) -> Vec<String> {
    let dates: Vec<String> =
        sheet.iter().flat_map(|c| [c.start.as_deref(), c.finish.as_deref()]).chain([source.project.start.as_deref(), source.project.end.as_deref()]).flatten().filter_map(iso_date).collect();
    let (Some(first), Some(last)) = (dates.iter().min(), dates.iter().max()) else { return Vec::new() };
    let (first_year, last_year): (i64, i64) = (first[..4].parse().unwrap_or(0), last[..4].parse().unwrap_or(0));
    let mut out = Vec::new();
    for holiday in &source.holidays {
        if let Some(from) = holiday.from.as_deref().and_then(iso_date) {
            let to = holiday.to.as_deref().and_then(iso_date).filter(|to| to >= &from).unwrap_or_else(|| from.clone());
            // A range longer than a year is not a holiday: a bound against damaged rows.
            for n in days(&from)..=days(&to).min(days(&from) + 366) {
                out.push(fechas::from_days(n));
            }
        } else if let (Some(day), Some(month)) = (holiday.day, holiday.month) {
            for year in first_year..=last_year {
                out.extend(fechas::date(year, month as u32, day as u32));
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// The pie: Delphin's own lines when it has them, else the presupuesto's percentages.
/// A Delphin line's formula names its variables in brackets (`[costo_directo] + [monto_gsgs]`):
/// they become Metra's aliases (`CD + GG`); a percentage applies to the direct cost.
fn footer_of(source: &Source, report: &mut Report) -> Vec<FooterInfo> {
    if !source.footer.is_empty() {
        let mut taken: HashSet<String> = [DIRECT_COST.to_owned()].into_iter().collect();
        let aliases: Vec<String> = source.footer.iter().enumerate().map(|(at, line)| footer_alias(line.key.as_deref(), at, &mut taken)).collect();
        // Delphin's variable → alias: a line's key, and `monto_x` for the amount of `porcentaje_x`.
        let mut names: HashMap<String, &str> = [(DELPHIN_DIRECT_COST.to_owned(), DIRECT_COST)].into_iter().collect();
        for (line, alias) in source.footer.iter().zip(&aliases) {
            let Some(key) = line.key.as_deref().map(str::to_lowercase) else { continue };
            match key.strip_prefix("porcentaje_") {
                Some(rest) => names.insert(format!("monto_{rest}"), alias),
                None => names.insert(key, alias),
            };
        }
        return source
            .footer
            .iter()
            .zip(aliases.iter().cloned())
            .map(|(line, alias)| {
                let manual = ("manual", line.amount.unwrap_or(0.), String::new());
                let (method, value, formula) = if let Some(formula) = &line.formula {
                    match metra_formula(formula, &names) {
                        Ok(formula) => ("formula", 0., formula),
                        Err(unknown) => {
                            report.skipped.push(format!("pie «{}»: la fórmula «{formula}» usa [{unknown}], que no es una línea del pie; pasa como monto {:.2}", line.name, manual.1));
                            manual
                        }
                    }
                } else if let Some(percent) = line.percent.filter(|p| *p != 0.) {
                    ("percent", percent, String::new())
                } else {
                    manual
                };
                FooterInfo { alias, name: line.name.clone(), method: method.into(), value, formula, highlight: false, index: None }
            })
            .collect();
    }
    let budget = &source.budget;
    let percent =
        |alias: &str, name: &str, value: f64, base: &str| FooterInfo { alias: alias.into(), name: name.into(), method: "percent".into(), value, formula: base.into(), highlight: false, index: None };
    let mut lines = Vec::new();
    if budget.overhead != 0. {
        lines.push(percent("GG", "Gastos generales", budget.overhead, ""));
    }
    if budget.profit != 0. {
        lines.push(percent("UT", "Utilidad", budget.profit, ""));
    }
    if lines.is_empty() && budget.tax == 0. {
        return lines;
    }
    let sum: Vec<&str> = std::iter::once(DIRECT_COST).chain(lines.iter().map(|l| l.alias.as_str())).collect();
    lines.push(FooterInfo { alias: "ST".into(), name: "Subtotal".into(), method: "formula".into(), formula: sum.join(" + "), ..Default::default() });
    if budget.tax != 0. {
        lines.push(percent("IGV", "IGV", budget.tax, "ST"));
    }
    let total = if budget.tax != 0. { "ST + IGV" } else { "ST" };
    lines.push(FooterInfo { alias: "TOTAL".into(), name: "Total".into(), method: "formula".into(), formula: total.into(), highlight: true, ..Default::default() });
    lines
}

/// Metra's alias for a Delphin pie key: without Delphin's prefixes (`user_`, `porcentaje_`,
/// `monto_`), `GG` and `UT` for its overhead and profit, the initials of a key longer than Metra
/// takes (`costo_de_obra` → `CDO`), else `L1`, `L2`…; never the direct cost's, never repeated.
pub(crate) fn footer_alias(key: Option<&str>, at: usize, taken: &mut HashSet<String>) -> String {
    let key = key.unwrap_or_default().to_uppercase();
    let key = ["USER_", "PORCENTAJE_", "MONTO_"].iter().find_map(|p| key.strip_prefix(p)).unwrap_or(&key);
    let key: String = match key {
        "GSGS" | "GASTO" | "GASTOS" => "GG".into(),
        "UTILIDAD" => "UT".into(),
        key => key.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect(),
    };
    let key = if key.len() > ALIAS_MAX { key.split('_').filter_map(|w| w.chars().next()).collect() } else { key };
    let base = if key.len() <= ALIAS_MAX && key.starts_with(|c: char| c.is_ascii_alphabetic()) { key } else { format!("L{}", at + 1) };
    let mut alias = base.clone();
    let mut n = 1;
    while taken.contains(&alias) {
        n += 1;
        let suffix = n.to_string();
        alias = format!("{}{suffix}", &base[..base.len().min(ALIAS_MAX - suffix.len())]);
    }
    taken.insert(alias.clone());
    alias
}

/// A Delphin formula with its `[variables]` as aliases; the variable no line has, if any.
pub(crate) fn metra_formula(formula: &str, names: &HashMap<String, &str>) -> Result<String, String> {
    let mut out = String::with_capacity(formula.len());
    let mut rest = formula;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let Some(close) = rest[open..].find(']') else { return Err(rest[open + 1..].to_owned()) };
        let variable = rest[open + 1..open + close].trim();
        out.push_str(names.get(&variable.to_lowercase()).ok_or_else(|| variable.to_owned())?);
        rest = &rest[open + close + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn project_of(source: &Source, report: &mut Report) -> ProjectInfo {
    let p = &source.project;
    let start = p.start.as_deref().and_then(iso_date);
    let end = p.end.as_deref().and_then(iso_date);
    for (what, raw, parsed) in [("inicio", &p.start, &start), ("fin", &p.end, &end)] {
        if let (Some(raw), None) = (raw, parsed) {
            report.skipped.push(format!("proyecto: fecha de {what} «{raw}» no reconocida"));
        }
    }
    let (start, end) = match (start, end) {
        (Some(s), Some(e)) if e < s => {
            report.skipped.push("proyecto: la fecha de fin es anterior a la de inicio; no se copiaron".into());
            (None, None)
        }
        dates => dates,
    };
    let term_days = match (&start, &end) {
        (Some(s), Some(e)) => Some((days(e) - days(s) + 1) as u32),
        _ => None,
    };
    let name = if source.file_name.trim().is_empty() { p.name.clone() } else { source.file_name.clone() };
    let project_name = (!p.name.trim().is_empty() && p.name.trim() != name.trim()).then(|| p.name.trim().to_owned());
    ProjectInfo {
        name,
        project_name,
        client: p.client.clone(),
        district: p.district.clone(),
        province: p.province.clone(),
        department: p.department.clone(),
        address: p.locality.clone(),
        elaboration_date: None,
        start_date: start,
        end_date: end,
        status: None,
        term_days,
    }
}

/// The fórmula's area (Delphin's price region) and base month.
fn formula_of(source: &Source) -> Option<FormulaInfo> {
    let p = &source.project;
    let area = p.region.map(|r| r as i64).filter(|r| (1..=6).contains(r));
    let month = match (p.base_year, p.base_month) {
        (Some(y), Some(m)) if (1..=12).contains(&(m as i64)) && y >= 1900. => Some(format!("{}-{:02}", y as i64, m as i64)),
        _ => None,
    };
    (area.is_some() || month.is_some()).then_some(FormulaInfo { area, month })
}
