//! The projects of a database: what a project is (`project`) and reading and writing them
//! (`store`).

mod project;
mod store;

pub use metra_calc::calendario::{MAX_TERM_DAYS, term_days};
pub use project::{MAX_PROJECT_NAME_CHARS, Project, TermUnit};
pub(crate) use store::list_projects_page_for;
pub use store::{PROJECT_PAGE_SIZE, create_project, delete_project, delete_projects_batch, duplicate_project, get_project, list_projects_page, update_project_named};
