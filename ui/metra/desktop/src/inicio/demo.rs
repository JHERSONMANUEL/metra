//! Built-in sample workspace and civil engineering project so anyone downloading Metra can try
//! budgets, ACUs, takeoffs, rebar, overheads, polynomial formula, Gantt, critical path, S-curve,
//! and PDF/Excel export with a single click—no setup required.

use metra_backup::metra_files::{
    AcuInfo, FooterInfo, FormulaInfo, InputInfo, ItemInfo, LinkInfo, MeasureInfo, ProjectFile,
    ProjectInfo, ScheduleInfo, SteelInfo, TaskInfo,
};
#[cfg(not(test))]
use rust_i18n::t;

use super::Home;
use crate::comun::{config, on_tokio};
use crate::conexion::server::ServerSession;
use gpui_kit::*;

const DEFAULT_DIR: &str = "datos";
const DEFAULT_NAMESPACE: &str = "general";
const DEFAULT_DATABASE: &str = "principal";
const STARTER_PROJECT_NAME: &str = "Vivienda Unifamiliar";

impl Home {
    /// Silently initializes and connects to the default local Turso workspace on first launch
    /// (when no `config.json` exists yet), seeding a starter project if empty so the app opens
    /// ready to use immediately.
    #[cfg(not(test))]
    pub(crate) fn bootstrap_demo_workspace(&mut self, cx: &mut Context<Self>) {
        if self.session.is_some() || self.status.busy {
            return;
        }
        let runtime = self.runtime.clone();
        let data_dir = config::config_path().with_file_name(DEFAULT_DIR);
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move {
                std::fs::create_dir_all(&data_dir).map_err(|e| format!("No se pudo crear la carpeta local: {e}"))?;
                let mut session = ServerSession::local_auto(data_dir).await?;
                if session.namespaces.is_empty() {
                    session.create_namespace(DEFAULT_NAMESPACE.to_owned()).await?;
                } else if session.namespace.is_none() {
                    let first = session.namespaces[0].clone();
                    session.select_namespace(first).await?;
                }
                if session.databases.is_empty() {
                    session.create_database(DEFAULT_DATABASE.to_owned()).await?;
                } else if session.database.is_none() {
                    let first = session.databases[0].clone();
                    session.select_database(first).await?;
                }
                if session.projects.is_empty() {
                    let _ = session.import_project_file(demo_project_file()).await?;
                    if let Some(db) = session.database.clone() {
                        session.select_database(db).await?;
                    }
                }
                session.persist().await?;
                Ok::<_, crate::comun::errores::SessionError>(session)
            })
            .await;

            let _ = this.update(cx, |state, cx| {
                if state.session.is_some() || state.status.busy {
                    return;
                }
                if let Ok(session) = result {
                    state.saved = Some(session.profile.clone());
                    state.session = Some(session);
                    state.status.error = false;
                    state.status.message = t!("home.ready").into();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Opens (or creates automatically) the default local Turso workspace in the app's data
    /// folder with a group and database ready to work—no folder picker required.
    pub(crate) fn open_quick_local_workspace(&mut self, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        if self.session.is_some() {
            self.close_schedule(cx);
            self.close_plugin(cx);
            self.close_session(cx);
        }
        self.begin("Abriendo espacio local…", cx);
        let runtime = self.runtime.clone();
        let local_dir = config::config_path().with_file_name(DEFAULT_DIR);
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move {
                std::fs::create_dir_all(&local_dir).map_err(|e| format!("No se pudo crear el espacio local: {e}"))?;
                let mut session = ServerSession::local_auto(local_dir).await?;
                if session.namespaces.is_empty() {
                    session.create_namespace(DEFAULT_NAMESPACE.to_owned()).await?;
                } else if session.namespace.is_none() {
                    let first = session.namespaces[0].clone();
                    session.select_namespace(first).await?;
                }
                if session.databases.is_empty() {
                    session.create_database(DEFAULT_DATABASE.to_owned()).await?;
                } else if session.database.is_none() {
                    let first = session.databases[0].clone();
                    session.select_database(first).await?;
                }
                session.persist().await?;
                Ok(Some(session))
            })
            .await;
            let _ = this.update(cx, |state, cx| state.accept_session(result, cx));
        })
        .detach();
    }
}

/// Complete, realistic civil engineering sample project (budget + ACUs + takeoffs + rebar +
/// footer + Gantt schedule with dependencies).
pub(crate) fn demo_project_file() -> ProjectFile {
    let input = |name: &str, unit: &str, kind: &str, price: f64, index: &str| InputInfo {
        name: name.into(),
        unit: unit.into(),
        kind: kind.into(),
        price,
        index: Some(index.into()),
    };

    let title = |code: &str, name: &str| ItemInfo {
        code: code.into(),
        name: name.into(),
        title: true,
        ..Default::default()
    };

    let item = |code: &str, name: &str, unit: &str, productivity: f64, quantities: Vec<MeasureInfo>| ItemInfo {
        code: code.into(),
        name: name.into(),
        unit: unit.into(),
        productivity,
        hours: 8.0,
        quantities,
        ..Default::default()
    };

    let measure = |description: &str, times: f64, count: f64, length: Option<f64>, width: Option<f64>, height: Option<f64>| MeasureInfo {
        description: description.into(),
        times,
        count,
        length,
        width,
        height,
        formula: None,
    };

    let acu = |item_code: &str, input_name: &str, quantity: f64, crew: f64| AcuInfo {
        item: item_code.into(),
        subitem: false,
        input: input_name.into(),
        quantity,
        crew,
        waste: 0.0,
    };

    let task = |item_code: &str, days: u32, start: Option<&str>, prev: &[&str]| TaskInfo {
        item: item_code.into(),
        days: Some(days),
        crews: Some(1.0),
        start: start.map(str::to_owned),
        links: prev
            .iter()
            .map(|from| LinkInfo { from: (*from).into(), kind: "fs".into(), lag: 0, calendar: false })
            .collect(),
        progress: 0.0,
    };

    let trazo = item(
        "01.01.01",
        "Trazo, niveles y replanteo",
        "m2",
        200.0,
        vec![measure("Área total del lote (15.00 × 12.00 m)", 1.0, 1.0, Some(15.0), Some(12.0), None)],
    );
    let limpieza = item(
        "01.01.02",
        "Limpieza manual de terreno",
        "m2",
        120.0,
        vec![measure("Terreno completo del proyecto", 1.0, 1.0, Some(15.0), Some(12.0), None)],
    );
    let excavacion = item(
        "01.02.01",
        "Excavación de zanjas para cimientos",
        "m3",
        4.0,
        vec![
            measure("Ejes longitudinales A-A y B-B", 2.0, 1.0, Some(14.5), Some(0.6), Some(1.1)),
            measure("Ejes transversales 1-1 a 4-4", 4.0, 1.0, Some(7.2), Some(0.5), Some(1.1)),
        ],
    );
    let eliminacion = item(
        "01.02.02",
        "Eliminación de material excedente",
        "m3",
        20.0,
        vec![
            measure("Volumen excavado (esponjamiento 25%)", 1.0, 1.0, Some(34.98), Some(1.25), None),
        ],
    );
    let zapatas_conc = item(
        "01.03.01",
        "Concreto f'c=210 kg/cm2 en zapatas",
        "m3",
        20.0,
        vec![
            measure("Zapatas esquineras Z-1", 4.0, 1.0, Some(1.4), Some(1.4), Some(0.6)),
            measure("Zapatas centrales Z-2", 6.0, 1.0, Some(1.6), Some(1.6), Some(0.6)),
        ],
    );
    let mut zapatas_acero = item("01.03.02", "Acero corrugado fy=4200 kg/cm2 en zapatas", "kg", 250.0, Vec::new());
    zapatas_acero.steel = vec![
        SteelInfo { description: "Parrilla Z-1 (ambos sentidos)".into(), similar: 4.0, count: 14.0, bar: "1/2\"".into(), weight: 0.994, length: 1.25, hooks: true, hook_count: 2.0, hook_length: 0.2, ..Default::default() },
        SteelInfo { description: "Parrilla Z-2 (ambos sentidos)".into(), similar: 6.0, count: 16.0, bar: "1/2\"".into(), weight: 0.994, length: 1.45, hooks: true, hook_count: 2.0, hook_length: 0.2, ..Default::default() },
    ];
    let columnas_conc = item(
        "01.03.03",
        "Concreto f'c=210 kg/cm2 en columnas",
        "m3",
        10.0,
        vec![
            measure("Columnas C-1 (0.30 × 0.30 m)", 10.0, 1.0, Some(0.3), Some(0.3), Some(3.0)),
            measure("Columnas C-2 (0.25 × 0.40 m)", 6.0, 1.0, Some(0.25), Some(0.4), Some(3.0)),
        ],
    );
    let columnas_encofrado = item(
        "01.03.04",
        "Encofrado y desencofrado de columnas",
        "m2",
        10.0,
        vec![
            measure("Columnas C-1 (perímetro 1.20 m)", 10.0, 1.0, Some(1.2), None, Some(3.0)),
            measure("Columnas C-2 (perímetro 1.30 m)", 6.0, 1.0, Some(1.3), None, Some(3.0)),
        ],
    );
    let mut columnas_acero = item("01.03.05", "Acero corrugado fy=4200 kg/cm2 en columnas", "kg", 250.0, Vec::new());
    columnas_acero.steel = vec![
        SteelInfo { description: "Fierro longitudinal C-1 y C-2".into(), similar: 16.0, count: 6.0, bar: "5/8\"".into(), weight: 1.552, length: 3.6, hooks: true, hook_count: 1.0, hook_length: 0.25, ..Default::default() },
        SteelInfo { description: "Estribos C-1 y C-2".into(), similar: 16.0, count: 22.0, bar: "3/8\"".into(), weight: 0.56, length: 1.15, hooks: true, hook_count: 2.0, hook_length: 0.1, ..Default::default() },
    ];
    let muro = item(
        "02.01.01",
        "Muro de ladrillo King Kong de soga",
        "m2",
        9.5,
        vec![
            measure("Muros perimetrales longitudinales", 2.0, 1.0, Some(14.4), None, Some(2.8)),
            measure("Muros perimetrales transversales", 2.0, 1.0, Some(11.4), None, Some(2.8)),
            measure("Tabiques interiores", 3.0, 1.0, Some(6.5), None, Some(2.8)),
        ],
    );
    let tarrajeo = item(
        "02.01.02",
        "Tarrajeo de muros interiores",
        "m2",
        15.0,
        vec![
            measure("Muros perimetrales (cara interior)", 1.0, 1.0, Some(51.6), None, Some(2.8)),
            measure("Tabiques interiores (ambas caras)", 2.0, 3.0, Some(6.5), None, Some(2.8)),
        ],
    );
    let pintura = item(
        "02.01.03",
        "Pintura látex en muros interiores (2 manos)",
        "m2",
        35.0,
        vec![
            measure("Muros perimetrales (cara interior)", 1.0, 1.0, Some(51.6), None, Some(2.8)),
            measure("Tabiques interiores (ambas caras)", 2.0, 3.0, Some(6.5), None, Some(2.8)),
        ],
    );

    ProjectFile {
        app: super::update::CURRENT.to_owned(),
        project: ProjectInfo {
            name: STARTER_PROJECT_NAME.into(),
            project_name: Some("Construcción de Vivienda Unifamiliar de 2 Niveles".into()),
            client: Some("Metra".into()),
            district: Some("Miraflores".into()),
            province: Some("Lima".into()),
            department: Some("Lima".into()),
            elaboration_date: Some("2026-09-01".into()),
            start_date: Some("2026-09-01".into()),
            term_days: Some(60),
            ..Default::default()
        },
        formula: Some(FormulaInfo { area: Some(2), month: Some("2026-09".into()) }),
        inputs: vec![
            input("Capataz", "hh", "labor", 31.50, "47"),
            input("Operario", "hh", "labor", 27.52, "47"),
            input("Oficial", "hh", "labor", 22.10, "47"),
            input("Peón", "hh", "labor", 19.60, "47"),
            input("Cemento Portland Tipo I", "bls", "material", 28.50, "21"),
            input("Arena gruesa", "m3", "material", 58.00, "04"),
            input("Piedra chancada 1/2\"", "m3", "material", 65.00, "05"),
            input("Acero corrugado fy=4200 kg/cm2", "kg", "material", 4.65, "03"),
            input("Alambre negro N° 16", "kg", "material", 6.50, "02"),
            input("Madera tornillo", "p2", "material", 9.80, "43"),
            input("Clavos para madera", "kg", "material", 7.20, "02"),
            input("Ladrillo King Kong 18 huecos", "und", "material", 0.95, "17"),
            input("Pintura látex satinado", "gal", "material", 54.00, "54"),
            input("Mezcladora de concreto 9-11 p3", "hm", "equipment", 28.00, "48"),
            input("Vibrador de concreto 4 HP", "hm", "equipment", 16.00, "48"),
            input("Herramientas manuales", "%mo", "equipment", 0.0, "37"),
        ],
        items: vec![
            title("01", "ESTRUCTURAS"),
            title("01.01", "OBRAS PROVISIONALES Y PRELIMINARES"),
            trazo,
            limpieza,
            title("01.02", "MOVIMIENTO DE TIERRAS"),
            excavacion,
            eliminacion,
            title("01.03", "CONCRETO ARMADO"),
            zapatas_conc,
            zapatas_acero,
            columnas_conc,
            columnas_encofrado,
            columnas_acero,
            title("02", "ARQUITECTURA"),
            title("02.01", "MUROS, REVOQUES Y PINTURA"),
            muro,
            tarrajeo,
            pintura,
        ],
        acus: vec![
            // 01.01.01 Trazo
            acu("01.01.01", "Operario", 0.04, 1.0),
            acu("01.01.01", "Peón", 0.08, 2.0),
            acu("01.01.01", "Herramientas manuales", 3.0, 0.0),
            // 01.01.02 Limpieza
            acu("01.01.02", "Peón", 0.0667, 1.0),
            acu("01.01.02", "Herramientas manuales", 3.0, 0.0),
            // 01.02.01 Excavación
            acu("01.02.01", "Capataz", 0.2, 0.1),
            acu("01.02.01", "Peón", 2.0, 1.0),
            acu("01.02.01", "Herramientas manuales", 3.0, 0.0),
            // 01.02.02 Eliminación
            acu("01.02.02", "Peón", 0.8, 2.0),
            acu("01.02.02", "Herramientas manuales", 3.0, 0.0),
            // 01.03.01 Concreto zapatas
            acu("01.03.01", "Capataz", 0.08, 0.2),
            acu("01.03.01", "Operario", 0.8, 2.0),
            acu("01.03.01", "Oficial", 0.8, 2.0),
            acu("01.03.01", "Peón", 2.4, 6.0),
            acu("01.03.01", "Cemento Portland Tipo I", 9.73, 0.0),
            acu("01.03.01", "Arena gruesa", 0.52, 0.0),
            acu("01.03.01", "Piedra chancada 1/2\"", 0.53, 0.0),
            acu("01.03.01", "Mezcladora de concreto 9-11 p3", 0.4, 1.0),
            acu("01.03.01", "Vibrador de concreto 4 HP", 0.4, 1.0),
            acu("01.03.01", "Herramientas manuales", 3.0, 0.0),
            // 01.03.02 Acero zapatas
            acu("01.03.02", "Operario", 0.032, 1.0),
            acu("01.03.02", "Oficial", 0.032, 1.0),
            acu("01.03.02", "Acero corrugado fy=4200 kg/cm2", 1.05, 0.0),
            acu("01.03.02", "Alambre negro N° 16", 0.05, 0.0),
            acu("01.03.02", "Herramientas manuales", 3.0, 0.0),
            // 01.03.03 Concreto columnas
            acu("01.03.03", "Capataz", 0.16, 0.2),
            acu("01.03.03", "Operario", 1.6, 2.0),
            acu("01.03.03", "Oficial", 1.6, 2.0),
            acu("01.03.03", "Peón", 4.8, 6.0),
            acu("01.03.03", "Cemento Portland Tipo I", 9.73, 0.0),
            acu("01.03.03", "Arena gruesa", 0.52, 0.0),
            acu("01.03.03", "Piedra chancada 1/2\"", 0.53, 0.0),
            acu("01.03.03", "Mezcladora de concreto 9-11 p3", 0.8, 1.0),
            acu("01.03.03", "Vibrador de concreto 4 HP", 0.8, 1.0),
            acu("01.03.03", "Herramientas manuales", 3.0, 0.0),
            // 01.03.04 Encofrado columnas
            acu("01.03.04", "Operario", 0.8, 1.0),
            acu("01.03.04", "Oficial", 0.8, 1.0),
            acu("01.03.04", "Madera tornillo", 4.2, 0.0),
            acu("01.03.04", "Clavos para madera", 0.25, 0.0),
            acu("01.03.04", "Alambre negro N° 16", 0.2, 0.0),
            acu("01.03.04", "Herramientas manuales", 3.0, 0.0),
            // 01.03.05 Acero columnas
            acu("01.03.05", "Operario", 0.032, 1.0),
            acu("01.03.05", "Oficial", 0.032, 1.0),
            acu("01.03.05", "Acero corrugado fy=4200 kg/cm2", 1.07, 0.0),
            acu("01.03.05", "Alambre negro N° 16", 0.06, 0.0),
            acu("01.03.05", "Herramientas manuales", 3.0, 0.0),
            // 02.01.01 Muro ladrillo
            acu("02.01.01", "Operario", 0.8421, 1.0),
            acu("02.01.01", "Peón", 0.4211, 0.5),
            acu("02.01.01", "Ladrillo King Kong 18 huecos", 39.0, 0.0),
            acu("02.01.01", "Cemento Portland Tipo I", 0.3, 0.0),
            acu("02.01.01", "Arena gruesa", 0.035, 0.0),
            acu("02.01.01", "Herramientas manuales", 3.0, 0.0),
            // 02.01.02 Tarrajeo
            acu("02.01.02", "Operario", 0.5333, 1.0),
            acu("02.01.02", "Peón", 0.2667, 0.5),
            acu("02.01.02", "Cemento Portland Tipo I", 0.16, 0.0),
            acu("02.01.02", "Arena gruesa", 0.02, 0.0),
            acu("02.01.02", "Herramientas manuales", 3.0, 0.0),
            // 02.01.03 Pintura
            acu("02.01.03", "Operario", 0.2286, 1.0),
            acu("02.01.03", "Peón", 0.1143, 0.5),
            acu("02.01.03", "Pintura látex satinado", 0.055, 0.0),
            acu("02.01.03", "Herramientas manuales", 3.0, 0.0),
        ],
        footer: vec![
            FooterInfo { alias: "GG".into(), name: "Gastos Generales (10%)".into(), method: "percent".into(), value: 10.0, formula: "CD".into(), highlight: false, index: Some("39".into()) },
            FooterInfo { alias: "UT".into(), name: "Utilidad (8%)".into(), method: "percent".into(), value: 8.0, formula: "CD".into(), highlight: false, index: Some("39".into()) },
            FooterInfo { alias: "ST".into(), name: "SUBTOTAL".into(), method: "formula".into(), value: 0.0, formula: "CD + GG + UT".into(), highlight: true, index: None },
            FooterInfo { alias: "IGV".into(), name: "IGV (18%)".into(), method: "percent".into(), value: 18.0, formula: "ST".into(), highlight: false, index: None },
            FooterInfo { alias: "TOTAL".into(), name: "TOTAL PRESUPUESTO".into(), method: "formula".into(), value: 0.0, formula: "ST + IGV".into(), highlight: true, index: None },
        ],
        schedule: Some(ScheduleInfo {
            week: 0b011_1111,
            holidays: Vec::new(),
            tasks: vec![
                task("01.01.01", 2, Some("2026-09-01"), &[]),
                task("01.01.02", 2, None, &["01.01.01"]),
                task("01.02.01", 6, None, &["01.01.02"]),
                task("01.02.02", 3, None, &["01.02.01"]),
                task("01.03.02", 4, None, &["01.02.01"]),
                task("01.03.01", 3, None, &["01.03.02"]),
                task("01.03.05", 5, None, &["01.03.01"]),
                task("01.03.04", 5, None, &["01.03.05"]),
                task("01.03.03", 3, None, &["01.03.04"]),
                task("02.01.01", 10, None, &["01.03.03"]),
                task("02.01.02", 12, None, &["02.01.01"]),
                task("02.01.03", 7, None, &["02.01.02"]),
            ],
            workers_limit: None,
            machines_limit: None,
            crews_limit: None,
            workers_least: None,
        }),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn demo_project_imports_cleanly_into_local_turso() {
        let dir = crate::comun::test_path("demo_project_import");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut session = ServerSession::local_auto(dir).await.unwrap();
        session.create_namespace(DEFAULT_NAMESPACE.into()).await.unwrap();
        session.create_database(DEFAULT_DATABASE.into()).await.unwrap();
        let name = session.import_project_file(demo_project_file()).await.unwrap();
        assert_eq!(name, STARTER_PROJECT_NAME);
        assert!(session.read_project(&name).await.is_ok());
    }
}
