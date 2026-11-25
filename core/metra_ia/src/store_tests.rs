//! What the assistants read of a project and remember, on a temporary database.

use metra_core::conexion::Session;
use metra_core::proyecto::Project;

use crate::context;

async fn session() -> Session {
    let path = metra_core::comun::test_path("ia.server");
    let mut session = Session::local(path, true).await.unwrap();
    session.create_namespace("test".into()).await.unwrap();
    session.create_database("test".into()).await.unwrap();
    session
}

#[tokio::test]
async fn the_ai_context_brings_titles_and_the_same_partida_from_other_projects() {
    use metra_core::presupuesto::{BudgetChange, ImportMode, reportes::sheet};

    let mut session = session().await;
    let csv = "1,ARQUITECTURA,,\n1.1,MUROS,,\n1.1.1,Muro de ladrillo de soga,m2,12.5\n";
    let mut repos = Vec::new();
    for name in ["Casa", "Colegio"] {
        let mut project = Project::new(name).unwrap();
        project.district = Some("Wanchaq".into());
        session.save_project(None, project).await.unwrap();
        let repo = session.budget(name).await.unwrap();
        let snapshot = repo.apply(BudgetChange::Import { rows: sheet::parse_csv(csv).unwrap(), mode: ImportMode::Update }).await.unwrap();
        if name == "Casa" {
            let muro = snapshot.items.iter().find(|i| i.code == "01.01.01").unwrap().id.clone();
            repo.apply(BudgetChange::AddAcu {
                item: muro,
                input: None,
                kind: metra_core::comun::RecordId::new("input_type", "material"),
                name: "Ladrillo KK".into(),
                unit: "und".into(),
                price: 1.2,
                quantity: 39.,
                crew: 0.,
                waste: 5.,
                index: None,
            })
            .await
            .unwrap();
        }
        repos.push(repo);
    }
    let snapshot = repos[1].load().await.unwrap();
    let item = snapshot.items.iter().find(|i| i.code == "01.01.01").unwrap().id.clone();
    let context = context::item_context(&repos[1], &snapshot, &item).await.unwrap();
    assert_eq!(context.project, "Colegio");
    assert_eq!(context.place, "Wanchaq");
    assert_eq!(context.titles, ["1 ARQUITECTURA", "1.1 MUROS"]);
    assert_eq!((context.code.as_str(), context.unit.as_str()), ("1.1.1", "m2"));
    assert_eq!(context.similar.len(), 1, "only the other project's partida");
    assert_eq!(context.similar[0].project, "Casa");
    assert!((context.similar[0].quantities[0].total() - 12.5).abs() < 1e-9);
    let ladrillo = &context.similar[0].acu;
    assert_eq!(ladrillo.len(), 1, "the other project's ACU comes along");
    assert_eq!((ladrillo[0].input.as_str(), ladrillo[0].unit.as_str(), ladrillo[0].quantity, ladrillo[0].waste), ("Ladrillo KK", "und", 39., 5.));
    assert_eq!(context.inputs.len(), 0, "inputs are this project's only");

    // The same brick in Colegio at its own price: Casa's inputs assistant sees it.
    repos[1]
        .apply(BudgetChange::AddAcu {
            item: snapshot.items.iter().find(|i| i.code == "01.01.01").unwrap().id.clone(),
            input: None,
            kind: metra_core::comun::RecordId::new("input_type", "material"),
            name: "ladrillo kk".into(),
            unit: "und".into(),
            price: 1.5,
            quantity: 40.,
            crew: 0.,
            waste: 5.,
            index: None,
        })
        .await
        .unwrap();
    let casa = repos[0].load().await.unwrap();
    let inputs = context::inputs_context(&repos[0], &casa).await.unwrap();
    assert_eq!(inputs.rows.len(), 1);
    assert_eq!((inputs.rows[0].uses, inputs.rows[0].price), (1, 1.2));
    assert_eq!(inputs.rows[0].others, vec![("Colegio".to_string(), 1.5)]);
    let budget = context::budget_context(&repos[1], &snapshot).await.unwrap();
    assert_eq!(budget.rows.len(), 3);
    assert!(!budget.rows[2].analysed && budget.rows[2].measured);
}

#[tokio::test]
async fn ai_memory_keeps_each_conversation_apart_and_leaves_with_the_project() {
    use crate::memory::{self, Outcome};

    let mut session = session().await;
    session.save_project(None, Project::new("Obra").unwrap()).await.unwrap();
    let repo = session.budget("Obra").await.unwrap();
    let first = memory::remember(&repo, "inputs", "Obra", "ponlo 10 a todos", "Propuso: Precio…", Outcome::Proposed).await.unwrap();
    memory::remember(&repo, "inputs", "Obra", "súbelos 5 %", "Listo", Outcome::Answered).await.unwrap();
    memory::remember(&repo, "acu", "1.1 Muro", "arma el ACU", "Propuso: Agregar Peón", Outcome::Proposed).await.unwrap();
    memory::set_outcome(&repo, first, Outcome::Applied).await.unwrap();

    let inputs = memory::history(&repo, "inputs").await.unwrap();
    assert_eq!(inputs.iter().map(|m| m.question.as_str()).collect::<Vec<_>>(), ["ponlo 10 a todos", "súbelos 5 %"], "oldest first");
    assert_eq!(inputs[0].outcome, Outcome::Applied);
    assert_eq!(memory::history(&repo, "acu").await.unwrap().len(), 1, "each part has its own conversation");

    memory::forget(&repo, "inputs").await.unwrap();
    assert!(memory::history(&repo, "inputs").await.unwrap().is_empty());
    assert_eq!(memory::history(&repo, "acu").await.unwrap().len(), 1);

    session.remove_project("Obra").await.unwrap();
    let mut response = session.connection().query("SELECT * FROM ai_message;").await.unwrap();
    let rows: Vec<serde_json::Value> = response.take(0).unwrap();
    assert!(rows.is_empty(), "the project's memory goes with it");
}
