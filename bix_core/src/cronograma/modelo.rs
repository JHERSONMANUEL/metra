//! What the schedule stores for a project, as the rest of the schedule reads it: no database
//! here (`store` reads and writes it).

use crate::comun::RecordId;
use rustc_hash::FxHashMap;

use super::calendario::{Calendar, Date};
use super::recursos::{Limits, ResourceLimit};
use super::tareas::TaskSettings;

/// What the schedule stores for a project.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScheduleData {
    /// The start of the works, from the project's data; none: not set yet.
    pub start: Option<Date>,
    /// The end of the works, from the project's data; none: not set yet.
    pub end: Option<Date>,
    /// The project's plazo de ejecución in calendar days (its `term_days`, or from its start to
    /// its end); none: not set.
    pub term: Option<u32>,
    pub calendar: Calendar,
    /// The daily limits of the works.
    pub limits: Limits,
    /// The limits of single labor or equipment inputs.
    pub resource_limits: Vec<ResourceLimit>,
    /// What was set for each partida, by its id.
    pub tasks: FxHashMap<RecordId, TaskSettings>,
}
