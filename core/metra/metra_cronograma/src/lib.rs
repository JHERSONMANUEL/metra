//! Cronograma de obra: the budget's partidas laid out in working days. Durations come from the
//! metrado and the rendimiento (or are typed), partidas wait for others (predecesoras), and the
//! ruta crítica says which ones cannot slip. From the plan come the cronograma valorizado (with
//! its curva S and the avance real), the cronograma de adquisición de insumos and the reports.
//!
//! - `calendario`: dates, the working days of the week and the holidays.
//! - `tareas`: what the user sets for each partida and the duration it gives.
//! - `dependencias`: predecesoras as written (`1.2FC+2`), and the cycle check.
//! - `ruta_critica`: the CPM: earliest and latest dates, holguras, critical partidas.
//! - `valorizado`: amounts by period, the curva S and progress at a date.
//! - `insumos`: what each input costs by period, bought ahead.
//! - `recursos`: the crews typed days need, the workers and machines of each working day, and
//!   the durations the daily limits allow.
//! - `plazo`: shortens the ruta crítica until the works fit the project's plazo.
//! - `verificacion`: what must be right before printing (errors) and what is worth a look.
//! - `reportes`: PDF/Excel documents of all of it.
//! - `msproject`: the schedule as a Microsoft Project file (MSPDI XML).
//! - `store`: what the schedule stores (the calendar on the project, one `project_task` row per
//!   partida with something set). Dates and durations are never stored: they follow the budget.

mod calendario;
mod dependencias;
#[cfg(feature = "ia")]
pub mod ia;
mod insumos;
mod modelo;
pub mod msproject;
mod plazo;
mod recursos;
pub mod reportes;
mod ruta_critica;
mod store;
mod tareas;
mod valorizado;
pub mod verificacion;

pub use calendario::{Calendar, DEFAULT_WEEK, Date, WorkDays, peru_holidays};
pub use dependencias::{Link, LinkKind, MAX_LAG, check_cycle, parse_links, write_links};
pub use insumos::{Supplies, Supply, supplies};
pub use modelo::ScheduleData;
pub use plazo::{Fit, MAX_TERM_DAYS, fit_to_term, matches_term, span, term_days, term_target};
pub use recursos::{Limits, MAX_LIMIT, Resource, ResourceLimit, Resources, crews_at_work, durations, needed_crews, resources};
pub use ruta_critica::{CandidatePath, Plan, Task, candidate_paths, schedule};
pub use store::ScheduleStore;
pub use tareas::{MAX_CREWS, MAX_DAYS, MIN_RATE, Profile, Source, TaskSettings, jornadas, profile};
pub use valorizado::{Period, Progress, Span, Valued, progress_at, valorize};
