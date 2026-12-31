//! Shared report header and `metra_documento::Document` builder used by both budget reports
//! (`metra_presupuesto::reportes`) and schedule reports (`metra_cronograma::reportes`).

pub use metra_comun::Words;
use metra_comun::{DbError, Rule};
pub use metra_documento::{Document, PageSetup};
use serde::{Deserialize, Serialize};

use crate::BudgetRepository;

/// What the report's header says about the project.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ReportHeader {
    pub name: String,
    pub client: String,
    pub department: String,
    pub province: String,
    pub district: String,
    /// The project's elaboration date as typed (falling back to start_date or today).
    pub date: String,
}

impl BudgetRepository {
    pub async fn report_header(&self) -> Result<ReportHeader, DbError> {
        let conn = self.scoped().await?;
        let header: Option<ReportHeader> = conn
            .sql(
                "SELECT coalesce(nullif(trim(project_name), ''), reference_name) AS name, ifnull(client, '') AS client, ifnull(department, '') AS department,
                 ifnull(province, '') AS province, ifnull(district, '') AS district,
                 coalesce(elaboration_date, start_date, strftime('%d/%m/%Y', 'now')) AS date
                 FROM projects WHERE id = :project",
            )
            .bind("project", self.project_id())
            .one()
            .await?;
        header.ok_or(Rule::Gone(metra_comun::rule::Thing::Project).into())
    }
}

/// A report's document: its title, then the project's lines (owner, place, date) and `extra`.
/// `title` and the labels are keys of `words`.
pub fn document(header: &ReportHeader, setup: &PageSetup, words: Words, title: &'static str, extra: Vec<(&'static str, String)>) -> Document {
    let mut document = Document::new(&words(title), &header.name, setup);
    let word = |key| words(key).into_owned();
    document.labels = metra_documento::Labels {
        lang: word("report.lang"),
        page: word("report.page"),
        of: word("report.page_of"),
        curve: [word("report.curve_period"), word("report.curve_share"), word("report.curve_accumulated")],
        sheet: word("report.sheet"),
    };
    // Fixed compact header: PROYECTO (full width), then CLIENTE (left) + FECHA (fixed right).
    document.head = [("report.project", header.name.clone()), ("report.owner", header.client.clone()), ("report.date", header.date.clone())]
        .into_iter()
        .chain(extra)
        .map(|(label, value)| (words(label).into_owned(), value))
        .collect();
    document
}
