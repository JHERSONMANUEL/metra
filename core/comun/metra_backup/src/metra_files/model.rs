//! The file's data: what a `.metra` holds, named by what each row is (no ids). Serialised to JSON
//! by `format.rs`.

use serde::{Deserialize, Serialize};

/// The first eight bytes of a `.metra` file.
pub const MAGIC: &[u8; 8] = b"BIXPROJ\0";
/// The most JSON a file may hold once decompressed: a copy of the largest budget is a few MB,
/// so a small damaged or hostile file cannot make the import reserve gigabytes.
pub const MAX_JSON: u64 = 256 << 20;

/// The whole project, as the file holds it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectFile {
    /// The version of Metra that wrote it (for whoever reads the file; not checked).
    pub app: String,
    pub project: ProjectInfo,
    pub formula: Option<FormulaInfo>,
    pub inputs: Vec<InputInfo>,
    /// Titles and partidas in code order.
    pub items: Vec<ItemInfo>,
    /// Partidas used only inside others, by name.
    pub subitems: Vec<SubitemInfo>,
    /// The analysis rows of partidas and subpartidas.
    pub acus: Vec<AcuInfo>,
    /// The subpartidas (or partidas) used inside an analysis.
    pub subs: Vec<SubInfo>,
    /// The gastos generales in order: fixed, then variable.
    pub overheads: Vec<OverheadInfo>,
    /// The pie de presupuesto, in order.
    pub footer: Vec<FooterInfo>,
    /// The cronograma: its calendar and what was set for each partida. Absent in files written
    /// before it existed, and left out when the project has none (those files keep their bytes).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule: Option<ScheduleInfo>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectInfo {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    pub client: Option<String>,
    pub district: Option<String>,
    pub province: Option<String>,
    pub department: Option<String>,
    pub address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elaboration_date: Option<String>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub status: Option<String>,
    pub term_days: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FormulaInfo {
    pub area: Option<i64>,
    pub month: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InputInfo {
    pub name: String,
    pub unit: String,
    /// `labor`, `material`, `equipment`, `subcontract` or `subitem`.
    pub kind: String,
    pub price: f64,
    /// Its unified price index (`21`), when it has one.
    pub index: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemInfo {
    pub code: String,
    pub name: String,
    pub unit: String,
    pub title: bool,
    pub productivity: f64,
    pub hours: f64,
    pub specs: String,
    /// Direct metrado when the partida has no measurement or steel rows (`quantities` & `steel` empty).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub quantity: f64,
    pub quantities: Vec<MeasureInfo>,
    /// Its metrado de acero, when it is measured in kilos.
    pub steel: Vec<SteelInfo>,
}

fn is_zero(v: &f64) -> bool {
    *v == 0.
}

/// A group of equal bars: lengths in metres, `weight` in kilos per metre.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SteelInfo {
    pub description: String,
    pub similar: f64,
    pub count: f64,
    pub bar: String,
    pub weight: f64,
    pub length: f64,
    pub hooks: bool,
    pub hook_count: f64,
    pub hook_length: f64,
    pub splices: bool,
    pub splice_count: f64,
    pub splice_length: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeasureInfo {
    pub description: String,
    /// «N.° veces».
    pub times: f64,
    pub count: f64,
    pub length: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    /// A row worked out by its own formula (`Measurement::formula`).
    pub formula: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubitemInfo {
    pub name: String,
    pub unit: String,
    pub productivity: f64,
    pub hours: f64,
    pub specs: String,
}

/// An analysis row. `item` is a partida's code, or a subpartida's name when `subitem` is set.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AcuInfo {
    pub item: String,
    pub subitem: bool,
    pub input: String,
    pub quantity: f64,
    pub crew: f64,
    pub waste: f64,
}

/// A subpartida (or partida) used inside an analysis, as `AcuInfo` names its owner.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubInfo {
    pub item: String,
    pub subitem: bool,
    pub sub: String,
    pub sub_is_subitem: bool,
    pub quantity: f64,
    pub waste: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OverheadInfo {
    pub section: String,
    pub kind: String,
    pub name: String,
    pub unit: String,
    pub quantity: f64,
    pub months: Option<f64>,
    pub share: f64,
    pub price: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FooterInfo {
    pub alias: String,
    pub name: String,
    pub method: String,
    pub value: f64,
    pub formula: String,
    pub highlight: bool,
    pub index: Option<String>,
}

/// The cronograma: the working days of the week (bit 0 Monday … bit 6 Sunday), the holidays
/// (`2026-07-28`), the daily limits (none: no limit; older files have none) and what was set for
/// each partida.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScheduleInfo {
    pub week: u8,
    pub holidays: Vec<String>,
    pub tasks: Vec<TaskInfo>,
    pub workers_limit: Option<f64>,
    pub machines_limit: Option<f64>,
    pub crews_limit: Option<u32>,
    pub workers_least: Option<f64>,
}

/// What was set for one partida, by its code: days typed (0: a hito), crews, predecesoras, a
/// date not to start before (`2026-07-28`) and the avance real in %.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskInfo {
    pub item: String,
    pub days: Option<u32>,
    pub crews: Option<f64>,
    pub links: Vec<LinkInfo>,
    pub start: Option<String>,
    pub progress: f64,
}

/// A predecesora: the partida's code, the kind (`fs`, `ss`, `ff`, `sf`) and the desfase in
/// working days, or calendar days when `calendar` (absent in older files: working days).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LinkInfo {
    pub from: String,
    pub kind: String,
    pub lag: i32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub calendar: bool,
}
