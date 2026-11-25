//! The schedule's data: what is set for each partida and the calendar, read back after each
//! write, refused across projects, and gone with its partida or its project.

use super::*;
use crate::cronograma::ScheduleStore;
use crate::cronograma::{Calendar, Date, Limits, Link, LinkKind, TaskSettings};
use crate::presupuesto::{BudgetChange, BudgetRepository, ItemKind};

async fn add(repo: &BudgetRepository, name: &str) {
    repo.apply(BudgetChange::SaveItem { id: None, parent: None, kind: ItemKind::Item, code: None, name: name.into(), unit: "m2".into(), productivity: 10. }).await.unwrap();
}

#[tokio::test]
async fn tasks_and_calendar_are_kept_and_go_with_their_rows() {
    let mut session = session().await;
    let mut project = Project::new("Cronograma").unwrap();
    project.start_date = Some("2026-03-02".into());
    session.save_project(None, project).await.unwrap();
    session.save_project(None, Project::new("Otra").unwrap()).await.unwrap();
    let repo = session.budget("Cronograma").await.unwrap();
    add(&repo, "Excavación").await;
    add(&repo, "Relleno").await;
    let items = repo.load().await.unwrap().into_sheet().items;
    let (first, second) = (items[0].id.clone(), items[1].id.clone());

    let empty = repo.schedule_data().await.unwrap();
    assert_eq!(empty.start, Date::parse("2026-03-02"));
    assert_eq!(empty.calendar, Calendar::default());
    assert!(empty.tasks.is_empty());

    let settings = TaskSettings {
        days: Some(4),
        crews: Some(2.5),
        links: vec![Link { from: first.clone(), kind: LinkKind::StartStart, lag: 2, calendar: false }],
        start: Date::parse("2026-03-10"),
        progress: 25.,
    };
    let data = repo.save_task(&second, &settings).await.unwrap();
    assert_eq!(data.tasks.get(&second), Some(&settings));

    let calendar = Calendar::new(0b1_1111, vec![Date::parse("2026-07-28").unwrap()]).unwrap();
    assert_eq!(repo.save_calendar(&calendar).await.unwrap().calendar, calendar);

    // The daily limits stay with the project; what is out of range is none.
    assert_eq!(empty.limits, Limits::default());
    let limits = Limits { crews: Some(3), workers: Some(20.), machines: None, least: Some(5.) };
    assert_eq!(repo.save_limits(limits).await.unwrap().limits, limits);
    assert_eq!(repo.save_limits(Limits { crews: Some(500), ..limits }).await.unwrap().limits.crews, None);

    // A link to another project's partida is refused.
    let other = session.budget("Otra").await.unwrap();
    add(&other, "Ajena").await;
    let foreign = other.load().await.unwrap().into_sheet().items[0].id.clone();
    let bad = TaskSettings { links: vec![Link { from: foreign, kind: LinkKind::FinishStart, lag: 0, calendar: false }], ..Default::default() };
    assert!(repo.save_task(&first, &bad).await.is_err());

    // Nothing set: the row goes.
    assert!(repo.save_task(&second, &TaskSettings::default()).await.unwrap().tasks.is_empty());

    // A partida's row goes with it.
    repo.save_task(&first, &TaskSettings { progress: 50., ..Default::default() }).await.unwrap();
    repo.apply(BudgetChange::DeleteItem(first)).await.unwrap();
    assert!(repo.schedule_data().await.unwrap().tasks.is_empty());

    // And every row with the project.
    repo.save_task(&second, &TaskSettings { days: Some(3), ..Default::default() }).await.unwrap();
    drop(repo);
    session.remove_project("Cronograma").await.unwrap();
    let left: Option<i64> = session.connection.query("RETURN count(SELECT id FROM project_task);").await.unwrap().take(0).unwrap();
    assert_eq!(left, Some(0));
}
