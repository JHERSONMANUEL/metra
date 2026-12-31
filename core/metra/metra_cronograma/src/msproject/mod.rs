//! Microsoft Project XML export (MSPDI schema `mspdi_pj14.xsd`, compatible with MS Project
//! 2010–2024, ProjectLibre and GanttProject).
//!
//! Exports **every** title and partida of the budget in order with:
//! - strictly sequential `<UID>` / `<ID>` (`1..=N`, plus project summary `0`),
//! - normalized `<OutlineLevel>` (never jumping by >1) and matching `<OutlineNumber>` + `<WBS>`,
//! - `<Summary>1</Summary>` only on rows that actually have children (empty titles stay valid),
//! - project `<StartDate>` / `<FinishDate>` and every task's start, finish, duration (8h/day),
//!   milestone flag, progress and SNET constraint,
//! - all valid `<PredecessorLink>` dependencies (FF/FS/SF/SS with working-day or calendar-day lag),
//! - working week in `<WeekDays>` and holidays in `<Exceptions>`,
//! - child elements in strict `mspdi_pj14.xsd` `<xs:sequence>` order so MS Project imports
//!   without warnings or dropped links.

mod export;
mod import;

pub use export::{project_xml, project_xml_with_resources};
pub use import::{ProjectImport, import_project_xml};

/// Minutes of work in a standard day (8 h: 08:00–12:00 and 13:00–17:00).
pub(super) const DAY_MINUTES: u32 = 8 * 60;


#[cfg(test)]
mod tests {
    use super::*;
    use super::export::sanitize_material_label;
    use crate::dependencias::LinkKind;
    use crate::modelo::ScheduleData;
    use metra_comun::RecordId;
    use metra_datos::{BudgetItem, IndexedSnapshot};
    use rustc_hash::FxHashMap;
    use crate::calendario::{Calendar, Date};
    use crate::dependencias::Link;
    use crate::ruta_critica::schedule;
    use crate::tareas::TaskSettings;
    use crate::tareas::tests::item;

    fn title(code: &str) -> BudgetItem {
        let mut row = item(code, 0., 0.);
        row.kind = "title".into();
        row
    }

    #[test]
    fn the_project_goes_with_its_links_and_calendar() {
        let mut a = item("01", 20., 10.);
        a.item = "Excavación <zanjas> & cimientos".into();
        let b = item("02", 30., 10.);
        let mut settings = FxHashMap::default();
        settings.insert(b.id.clone(), TaskSettings { links: vec![Link { from: a.id.clone(), kind: LinkKind::StartStart, lag: 1, calendar: false }], progress: 50., ..Default::default() });
        let items = vec![a, b];
        let data = ScheduleData {
            start: Date::parse("2026-01-05"),
            end: None,
            term: None,
            limits: Default::default(),
            resource_limits: Vec::new(),
            calendar: Calendar::new(0b1_1111, vec![Date::parse("2026-01-07").unwrap()]).unwrap(),
            tasks: settings,
        };
        let plan = schedule(&items, &data.tasks, &data.calendar, Date::parse("2026-01-05").unwrap());
        let xml = project_xml("Casa & Co", &items, &data, &plan);
        assert!(xml.contains("<Name>Casa &amp; Co</Name>"));
        assert!(xml.contains("<Name>Excavación &lt;zanjas&gt; &amp; cimientos</Name>"));
        assert!(xml.contains("<PredecessorUID>1</PredecessorUID><Type>3</Type><CrossProject>0</CrossProject><LinkLag>4800</LinkLag><LagFormat>7</LagFormat>"), "CC+1 day");
        assert!(xml.contains("<Duration>PT16H0M0S</Duration>"), "2 days of 8 h");
        assert!(xml.contains("<PercentComplete>50</PercentComplete>"));
        assert!(xml.contains("<DayType>1</DayType><DayWorking>0</DayWorking>"), "Sunday off");
        assert!(xml.contains("<DayType>2</DayType><DayWorking>1</DayWorking>"), "Monday worked");
        assert!(xml.contains("<Exceptions>\n<Exception>"), "MSPDI 2010+ calendar exceptions");
        assert!(xml.contains("<FromDate>2026-01-07T00:00:00</FromDate>"), "the holiday");
        assert_eq!(xml.matches("<Task>").count(), 3, "the project's summary and two partidas");

        // Verify strict XSD tag order inside task 2:
        // Active -> Manual -> Type -> ... -> Milestone -> Summary -> Critical -> PercentComplete -> ConstraintType -> CalendarUID -> PredecessorLink.
        let task2 = xml.split("<UID>2</UID>").nth(1).unwrap();
        let pos = |tag: &str| task2.find(tag).unwrap_or_else(|| panic!("missing {tag}"));
        assert!(pos("<Active>") < pos("<Manual>"));
        assert!(pos("<Manual>") < pos("<Type>"));
        assert!(pos("<Milestone>") < pos("<Summary>"));
        assert!(pos("<Summary>") < pos("<Critical>"));
        assert!(pos("<Critical>") < pos("<PercentComplete>"));
        assert!(pos("<PercentComplete>") < pos("<ConstraintType>"));
        assert!(pos("<ConstraintType>") < pos("<CalendarUID>"));
        assert!(pos("<CalendarUID>") < pos("<PredecessorLink>"));
    }

    #[test]
    fn all_titles_including_empty_ones_export_with_valid_outline_levels() {
        // Title 01 has child 01.01.01 (jumps depth 1 -> 3: must normalize to level 2).
        // Title 02 is empty (no children: must still export, with Summary=0 and sequential ID).
        let t1 = title("01");
        let p1 = item("01.01.01", 10., 10.);
        let t2 = title("02");
        let items = vec![t1, p1, t2];
        let data = ScheduleData {
            start: Date::parse("2026-02-02"),
            end: None,
            term: None,
            limits: Default::default(),
            resource_limits: Vec::new(),
            calendar: Calendar::default(),
            tasks: FxHashMap::default(),
        };
        let plan = schedule(&items, &data.tasks, &data.calendar, Date::parse("2026-02-02").unwrap());
        let xml = project_xml("Obra", &items, &data, &plan);

        // Project summary (0) + 3 rows = 4 tasks, zero gaps in IDs.
        assert_eq!(xml.matches("<Task>").count(), 4);
        assert!(xml.contains("<UID>1</UID>\n<ID>1</ID>"));
        assert!(xml.contains("<UID>2</UID>\n<ID>2</ID>"));
        assert!(xml.contains("<UID>3</UID>\n<ID>3</ID>"));

        let tasks_xml = xml.split("<Tasks>").nth(1).unwrap();
        // Task 1 (title 01) has child -> Summary=1, OutlineLevel=1.
        let task1 = tasks_xml.split("<UID>1</UID>").nth(1).unwrap().split("</Task>").next().unwrap();
        assert!(task1.contains("<OutlineLevel>1</OutlineLevel>"));
        assert!(task1.contains("<Summary>1</Summary>"));

        // Task 2 (01.01.01) normalized from depth 3 to OutlineLevel=2 (no jump from 1 to 3).
        let task2 = tasks_xml.split("<UID>2</UID>").nth(1).unwrap().split("</Task>").next().unwrap();
        assert!(task2.contains("<OutlineLevel>2</OutlineLevel>"));
        assert!(task2.contains("<OutlineNumber>1.1</OutlineNumber>"));
        assert!(task2.contains("<WBS>1.1.1</WBS>"));

        // Task 3 (empty title 02) exported with Summary=0 so MS Project never rejects it.
        let task3 = tasks_xml.split("<UID>3</UID>").nth(1).unwrap().split("</Task>").next().unwrap();
        assert!(task3.contains("<OutlineLevel>1</OutlineLevel>"));
        assert!(task3.contains("<Summary>0</Summary>"));
    }

    #[test]
    fn resources_and_assignments_export_in_strict_xsd_order() {
        use metra_datos::{AcuRow, Amount, BudgetSnapshot, ProjectInput, Sheet};
        use std::sync::Arc;

        let mut a = item("01.01", 10., 5.); // 2 days = 16 h
        a.total_cost = Amount::new(10. * (50. + 20.)); // 700 S/
        let peon = ProjectInput {
            id: RecordId::new("project_input", "peon"),
            input: RecordId::new("input", "peon"),
            name: "Peón".into(),
            price: Amount::new(20.),
            unit_name: "hh".into(),
            type_id: RecordId::new("input_type", "labor"),
            type_name: "Mano de obra".into(),
            index: None,
        };
        let cemento = ProjectInput {
            id: RecordId::new("project_input", "cemento"),
            input: RecordId::new("input", "cemento"),
            name: "Cemento Portland".into(),
            price: Amount::new(25.),
            unit_name: "bls".into(),
            type_id: RecordId::new("input_type", "material"),
            type_name: "Materiales".into(),
            index: None,
        };
        let acu = |key: &str, inp: &ProjectInput, partial: f64| AcuRow {
            id: RecordId::new("project_acu", key),
            item_id: a.id.clone(),
            input_id: inp.id.clone(),
            quantity: Amount::default(),
            crew_size: Amount::default(),
            waste: Amount::default(),
            labor_base: Amount::default(),
            applied_price: Amount::default(),
            partial_cost: Amount::new(partial),
        };
        let sheet = Sheet { items: vec![title("01"), a.clone()], inputs: vec![cemento, peon], acus: vec![acu("1", &ProjectInput { id: RecordId::new("project_input", "cemento"), input: RecordId::new("input", "cemento"), name: String::new(), price: Amount::default(), unit_name: String::new(), type_id: RecordId::new("input_type", "material"), type_name: String::new(), index: None }, 50.), acu("2", &ProjectInput { id: RecordId::new("project_input", "peon"), input: RecordId::new("input", "peon"), name: String::new(), price: Amount::default(), unit_name: String::new(), type_id: RecordId::new("input_type", "labor"), type_name: String::new(), index: None }, 20.)], ..Default::default() };
        let snapshot = IndexedSnapshot::new(BudgetSnapshot {
            project: RecordId::new("project", "p"),
            sheet: Arc::new(sheet),
            overhead: Default::default(),
            footer: Default::default(),
            footer_templates: Default::default(),
            overhead_templates: Default::default(),
            steel_bars: Default::default(),
        });
        let data = ScheduleData {
            start: Date::parse("2026-01-05"),
            end: None,
            term: None,
            limits: Default::default(),
            resource_limits: Vec::new(),
            calendar: Calendar::default(),
            tasks: FxHashMap::default(),
        };
        let plan = schedule(&snapshot.items, &data.tasks, &data.calendar, Date::parse("2026-01-05").unwrap());
        let xml = project_xml_with_resources("Obra", &snapshot, &data, &plan);

        // Resources: Peón (Work, Type=1, Group=MANO DE OBRA) first, then Cemento (Material, Type=0, MaterialLabel=bls).
        let resources = xml.split("<Resources>").nth(1).unwrap().split("</Resources>").next().unwrap();
        assert_eq!(resources.matches("<Resource>").count(), 2);
        assert!(resources.contains("<Name>Peón</Name>\n<Type>1</Type>"));
        assert!(resources.contains("<Group>MANO DE OBRA</Group>"));
        assert!(resources.contains("<Name>Cemento Portland</Name>\n<Type>0</Type>\n<IsNull>0</IsNull>\n<MaterialLabel>bls</MaterialLabel>"));

        // Assignments: TaskUID 2 gets both resources, strict XSD order: UID < TaskUID < ResourceUID < Cost < Finish < Start < Units < Work.
        let assigns = xml.split("<Assignments>").nth(1).unwrap().split("</Assignments>").next().unwrap();
        assert_eq!(assigns.matches("<Assignment>").count(), 2);
        assert!(assigns.contains("<TaskUID>2</TaskUID>\n<ResourceUID>1</ResourceUID>\n<Cost>200.00</Cost>"));
        assert!(assigns.contains("<Work>PT10H0M0S</Work>"), "200 / 20 = 10 hh");
        assert!(assigns.contains("<TaskUID>2</TaskUID>\n<ResourceUID>2</ResourceUID>\n<Cost>500.00</Cost>"));
        assert!(assigns.contains("<Units>20.0000</Units>"), "500 / 25 = 20 bls");
        let a1 = assigns.split("<Assignment>").nth(1).unwrap();
        let pos = |tag: &str| a1.find(tag).unwrap_or_else(|| panic!("missing {tag}"));
        assert!(pos("<Cost>") < pos("<Finish>"));
        assert!(pos("<Finish>") < pos("<Start>"));
        assert!(pos("<Start>") < pos("<Units>"));
        assert!(pos("<Units>") < pos("<Work>"));
        assert!(xml.contains("<Type>1</Type>"));
        assert!(xml.contains("<EffortDriven>0</EffortDriven>"));
        assert!(xml.contains("<RemainingDuration>PT16H0M0S</RemainingDuration>"));
    }

    #[test]
    fn material_labels_never_violate_ms_project_rules() {
        assert_eq!(sanitize_material_label("m"), "m.");
        assert_eq!(sanitize_material_label("M"), "M.");
        assert_eq!(sanitize_material_label("mes"), "mes.");
        assert_eq!(sanitize_material_label("día"), "día.");
        assert_eq!(sanitize_material_label("hr"), "hr.");
        assert_eq!(sanitize_material_label("bls"), "bls");
        assert_eq!(sanitize_material_label("m3"), "m3");
        assert_eq!(sanitize_material_label("[kg],;"), "kg");
        assert!(sanitize_material_label(&"x".repeat(50)).chars().count() <= 32);
    }

    #[test]
    fn round_trip_export_and_import_updates_only_schedule_fields() {
        let a = item("01.01", 20., 10.); // 2 days yield
        let b = item("01.02", 30., 10.); // 3 days yield
        let items = vec![title("01"), a.clone(), b.clone()];
        let start = Date::parse("2026-01-05").unwrap();
        let mut settings = FxHashMap::default();
        settings.insert(
            b.id.clone(),
            TaskSettings {
                days: Some(5),
                links: vec![Link { from: a.id.clone(), kind: LinkKind::StartStart, lag: 2, calendar: false }],
                ..Default::default()
            },
        );
        let data = ScheduleData { start: Some(start), end: None, term: None, limits: Default::default(), resource_limits: Vec::new(), calendar: Calendar::default(), tasks: settings };
        let plan = schedule(&items, &data.tasks, &data.calendar, start);
        let xml = project_xml("Puente", &items, &data, &plan);

        // Import back into a fresh schedule (empty settings): only B should change (days=5, SS+2 from A).
        let empty = ScheduleData { start: Some(start), end: None, term: None, limits: Default::default(), resource_limits: Vec::new(), calendar: Calendar::default(), tasks: FxHashMap::default() };
        let empty_plan = schedule(&items, &empty.tasks, &empty.calendar, start);
        let imported = import_project_xml(&xml, &items, &empty, &empty_plan).unwrap();
        assert_eq!(imported.matched, 2);
        assert_eq!(imported.unmatched, 0);
        assert_eq!(imported.dropped_links, 0);
        assert_eq!(imported.tasks.len(), 1);
        assert_eq!(imported.tasks[0].0, b.id);
        assert_eq!(imported.tasks[0].1.days, Some(5));
        assert_eq!(imported.tasks[0].1.links, vec![Link { from: a.id, kind: LinkKind::StartStart, lag: 2, calendar: false }]);
        assert_eq!(imported.tasks[0].1.start, None);
    }
}
