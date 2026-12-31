//! Session and budget tests on temporary databases, one module per area.

#[allow(unused_imports)]
pub(super) use crate::TransferStore;
#[allow(unused_imports)]
pub(super) use metra_conexion::conexion::{ConnectionError, Refusal, Session};
#[allow(unused_imports)]
pub(super) use metra_conexion::proyecto::Project;
#[allow(unused_imports)]
pub(super) use metra_presupuesto::{BudgetStore, CatalogStore};

mod budget;
mod catalog;
mod projects;
mod reload;
mod remove;
mod scale;
mod schedule;
mod steel;
mod ten_thousand;
mod transfer;

async fn session() -> Session {
    let path = metra_comun::test_path("projects.server");
    let mut session = Session::local(path, true).await.unwrap();
    session.create_namespace("test".into()).await.unwrap();
    session.create_database("test".into()).await.unwrap();
    session
}
