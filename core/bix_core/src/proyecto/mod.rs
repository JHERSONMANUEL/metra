//! The projects of a database: what a project is (`project`) and reading and writing them
//! (`store`); and the catalogs every project of it shares, with what uses each row (`catalogs`).

mod catalogs;
mod project;
mod store;

pub use crate::cronograma::{MAX_TERM_DAYS, term_days};
pub use catalogs::{CATALOG_PAGE, CatalogChange, CatalogEntry, CatalogList, SIMILAR_GROUPS, Usage, change_catalog, clean_catalogs, list_catalog, similar_catalog};
pub use project::{MAX_PROJECT_NAME_CHARS, Project, TermUnit};
pub use store::{create_project, delete_project, get_project, list_projects_page, update_project_named};
