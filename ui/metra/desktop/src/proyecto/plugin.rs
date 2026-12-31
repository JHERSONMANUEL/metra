//! Native in-process backups, conversions, and 3-level Import/Export (Groups, Databases, Projects):
//! - Groups: physically copy or move `<group>/<db>.db` folders into/out of the active space (or sync with Turso Cloud Org)
//! - Databases: auto-detect Metra `.db` (direct physical copy/move) vs Delphin `.sqlite` (SQL conversion) vs single project files
//! - Projects: mix & match `.metra`, `.bix`, `.dprj`, Metra `.db`, and Delphin `.sqlite` into/out of the active database

use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        dialog::DialogFooter,
        input::{Input, InputEvent, InputState},
    },
    prelude::FluentBuilder,
    *,
};
use metra_backup::metra_files::ProjectFile;
use metra_backup::plugin::Task;
use metra_comun::scoped_db::DbScope;
use metra_conexion::conexion::{
    Expiry,
    inspect::{MetraProjectSummary, SqliteOrigin, inspect_sqlite},
};
use metra_delphin::delphin::{
    dprj,
    read::{BudgetRow, Delphin},
    to_metra,
};
use metra_transferencia::TransferStore;
use rust_i18n::t;

use crate::{
    conexion::server::ServerSession,
    inicio::{Command, Home, Side},
    proyecto::side::format_bytes,
};

/// Maximum accepted `.metra` / `.dprj` file size (256 MiB).
const METRA_MAX: u64 = 256 << 20;
/// Maximum stem length for exported file names.
const NAME_MAX: usize = 60;

/// 3-level hierarchy scope shared by Import and Export.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BackupScope {
    Groups,
    Databases,
    Projects,
}

/// Target format when exporting individual projects.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExportFormat {
    Delphin,
    Metra,
}

impl ExportFormat {
    pub(crate) fn ext(self) -> &'static str {
        match self {
            Self::Delphin => "dprj",
            Self::Metra => "metra",
        }
    }
}

/// Origin/destination for an export job.
enum ExportTarget {
    Folder(PathBuf),
    File(PathBuf),
}

/// Where a project to import comes from.
#[derive(Clone)]
enum ProjectSource {
    MetraFile(PathBuf),
    MetraDb(PathBuf, String),
    DelphinDb(PathBuf, BudgetRow),
    DelphinDprj(PathBuf),
}

/// Discovered database inside a group folder for `BackupScope::Groups` import.
#[derive(Clone)]
struct GroupDbFile {
    slug: String,
    path: PathBuf,
    projects: Vec<String>,
}

/// A folder representing a Metra group ready to import.
#[derive(Clone)]
struct GroupSource {
    source_dir: PathBuf,
    target_name: String,
    dbs: Vec<GroupDbFile>,
    total_bytes: u64,
}

/// Kind of external file picked for `BackupScope::Databases` import.
#[derive(Clone)]
enum DbSourceKind {
    Metra {
        projects: Vec<MetraProjectSummary>,
        version: Option<String>,
    },
    Delphin {
        budgets: Vec<BudgetRow>,
    },
    ProjectFile {
        source: ProjectSource,
    },
    Invalid {
        reason: String,
    },
}

/// An external file inspected for `BackupScope::Databases` import.
#[derive(Clone)]
struct DbSource {
    path: PathBuf,
    target_name: String,
    size_bytes: u64,
    kind: DbSourceKind,
}

impl DbSource {
    fn is_valid(&self) -> bool {
        !matches!(self.kind, DbSourceKind::Invalid { .. })
    }
}

/// One selectable row rendered inside `ConversionView`'s main list.
enum ListRowKind {
    ImportGroup(GroupSource),
    ImportDb(DbSource),
    ImportProject(ProjectSource),
    ExportGroup(String),
    ExportDb(String),
    ExportProject(String),
}

struct ListRow {
    name: String,
    detail: String,
    badge: Option<&'static str>,
    tone: metra_ui::form::Tone,
    search_key: String,
    checked: bool,
    disabled: bool,
    kind: ListRowKind,
}

impl ListRow {
    #[allow(clippy::too_many_arguments)]
    fn new(
        name: String,
        detail: String,
        badge: Option<&'static str>,
        tone: metra_ui::form::Tone,
        disabled: bool,
        kind: ListRowKind,
    ) -> Self {
        let mut search_key = String::with_capacity(name.len() + detail.len() + 1);
        search_key.push_str(&name.to_lowercase());
        if !detail.is_empty() {
            search_key.push(' ');
            search_key.push_str(&detail.to_lowercase());
        }
        Self { name, detail, badge, tone, search_key, checked: !disabled, disabled, kind }
    }
}

/// How a background import/export job ended.
#[derive(Clone)]
enum Ended {
    Imported(usize, Option<String>),
    DatabaseImported { name: String, message: String, warning: Option<String> },
    CatalogChanged {
        message: String,
        warning: Option<String>,
        select_namespace: Option<String>,
        select_database: Option<String>,
        show_side: Option<Side>,
    },
    Said(String),
}

fn apply_ended(home: &WeakEntity<Home>, job: &Arc<AtomicBool>, ended: Ended, cx: &mut App) {
    let _ = home.update(cx, |state, cx| {
        if !state.plugin_cancel.as_ref().is_some_and(|active| Arc::ptr_eq(active, job)) {
            return;
        }
        state.plugin_progress = None;
        state.plugin_cancel = None;
        match ended {
            Ended::Imported(0, None) => {
                state.status.message = t!("plugin.closed").into();
                cx.notify();
            }
            Ended::Imported(count, stopped) => state.execute(Command::Imported(count, stopped), cx),
            Ended::DatabaseImported { name, message, warning } => {
                state.execute(Command::DatabaseImported { name, message, warning }, cx);
            }
            Ended::CatalogChanged { message, warning, select_namespace, select_database, show_side } => {
                state.execute(Command::CatalogChanged { message, warning, select_namespace, select_database, show_side }, cx);
            }
            Ended::Said(said) => {
                state.status.message = said.into();
                cx.notify();
            }
        }
        state.reclaim_ram_deferred(cx);
    });
}

pub(crate) struct ConversionView {
    task: Task,
    scope: BackupScope,
    session: ServerSession,
    runtime: Arc<tokio::runtime::Runtime>,
    home: WeakEntity<Home>,
    rows: Vec<ListRow>,
    /// Optional names pre-selected in the parent list (Groups, Databases, Projects) before opening Export.
    preselected: Option<std::collections::BTreeSet<String>>,
    /// When importing a single Delphin `.sqlite` in `BackupScope::Databases`, keeps the picked file
    /// while `rows` shows its individual budgets so the user can check/uncheck which ones convert.
    single_db: Option<DbSource>,
    query: Entity<InputState>,
    target_name: Entity<InputState>,
    move_physical: bool,
    export_format: ExportFormat,
    busy: bool,
    error: Option<SharedString>,
}

impl ConversionView {
    #[allow(clippy::too_many_arguments)]
    fn new(
        task: Task,
        scope: BackupScope,
        session: ServerSession,
        runtime: Arc<tokio::runtime::Runtime>,
        home: WeakEntity<Home>,
        preselected: Option<std::collections::BTreeSet<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Buscar…"));
        let target_name = cx.new(|cx| InputState::new(window, cx).placeholder("Nombre destino…"));
        cx.subscribe(&query, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        cx.subscribe(&target_name, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();

        let mut view = Self {
            task,
            scope,
            session,
            runtime,
            home,
            rows: Vec::new(),
            preselected,
            single_db: None,
            query,
            target_name,
            move_physical: false,
            export_format: ExportFormat::Metra,
            busy: false,
            error: None,
        };
        if task == Task::Export {
            view.populate_export_rows(cx);
        }
        view
    }

    fn title_and_hint(&self) -> (&'static str, &'static str) {
        match (self.task == Task::Import, self.scope) {
            (true, BackupScope::Groups) => ("Importar grupos", "Incorpora carpetas de grupos con sus bases .db directo a tu espacio."),
            (true, BackupScope::Databases) => (
                "Importar bases de datos",
                "Acepta archivos .db/.sqlite (Metra se copia directo; Delphin se convierte) al grupo activo.",
            ),
            (true, BackupScope::Projects) => (
                "Importar proyectos",
                "Combina .metra, .dprj, o bases .db/.sqlite hacia la base de datos abierta.",
            ),
            (false, BackupScope::Groups) => ("Exportar grupos", "Guarda grupos completos con sus bases .db (copia física o movimiento)."),
            (false, BackupScope::Databases) => ("Exportar bases de datos", "Guarda bases .db del grupo activo (copia física o movimiento)."),
            (false, BackupScope::Projects) => ("Exportar proyectos", "Genera archivos individuales .metra o .dprj de los proyectos marcados."),
        }
    }

    fn handoff(&self, window: &mut Window, cx: &mut Context<Self>, start: impl FnOnce(&mut Home, &mut Context<Home>)) {
        let _ = self.home.update(cx, start);
        window.close_dialog(cx);
    }

    fn pick_export_folder(
        &mut self,
        prompt: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_picked: impl FnOnce(&mut Home, PathBuf, &mut Context<Home>) + 'static,
    ) {
        let home = self.home.clone();
        self.busy = true;
        cx.notify();
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Some(folder) = chosen.await.ok().and_then(Result::ok).flatten().and_then(|p| p.into_iter().next()) else {
                let _ = this.update(cx, |view, cx| {
                    view.busy = false;
                    cx.notify();
                });
                return;
            };
            let _ = this.update_in(cx, |_, window, cx| {
                let _ = home.update(cx, |home, cx| on_picked(home, folder, cx));
                window.close_dialog(cx);
            });
        })
        .detach();
    }

    fn show_move_toggle(&self) -> bool {
        let import = self.task == Task::Import;
        !self.session.is_remote()
            && match self.scope {
                BackupScope::Groups => true,
                BackupScope::Databases => {
                    !import
                        || self.single_db.as_ref().is_some_and(|d| matches!(d.kind, DbSourceKind::Metra { .. }))
                        || self.rows.iter().any(|r| matches!(&r.kind, ListRowKind::ImportDb(d) if matches!(d.kind, DbSourceKind::Metra { .. })))
                }
                BackupScope::Projects => false,
            }
    }

    fn action_state(&self, cx: &App) -> (String, bool) {
        let import = self.task == Task::Import;
        let chosen = self.rows.iter().filter(|r| !r.disabled && r.checked).count();
        let can_groups = if import { self.session.can_create_namespace } else { !self.session.namespaces.is_empty() };
        let can_dbs = if import {
            self.session.namespace.is_some() && self.session.can_create_database
        } else {
            self.session.namespace.is_some() && !self.session.databases.is_empty()
        };
        let can_projects = self.session.has_metra_tables();

        match (import, self.scope) {
            (true, BackupScope::Groups) => {
                let single_ok = self.rows.len() != 1 || !self.target_name.read(cx).value().trim().is_empty();
                let lbl = if chosen == 1 { "Importar 1 grupo".to_owned() } else { format!("Importar {chosen} grupos") };
                (lbl, !self.busy && chosen > 0 && single_ok && can_groups)
            }
            (true, BackupScope::Databases) => {
                if let Some(db) = &self.single_db {
                    let name_ok = !self.target_name.read(cx).value().trim().is_empty();
                    let ready = match &db.kind {
                        DbSourceKind::Metra { .. } | DbSourceKind::ProjectFile { .. } => name_ok,
                        DbSourceKind::Delphin { .. } => name_ok && chosen > 0,
                        DbSourceKind::Invalid { .. } => false,
                    };
                    let lbl = match &db.kind {
                        DbSourceKind::Metra { .. } => if self.move_physical { "Mover base al grupo" } else { "Copiar base al grupo" }.to_owned(),
                        DbSourceKind::Delphin { .. } => format!("Crear base ({chosen} proy.)"),
                        _ => "Crear base".to_owned(),
                    };
                    (lbl, !self.busy && ready && can_dbs)
                } else {
                    let lbl = if chosen == 1 { "Importar 1 base".to_owned() } else { format!("Importar {chosen} bases") };
                    (lbl, !self.busy && chosen > 0 && can_dbs)
                }
            }
            (true, BackupScope::Projects) => {
                let lbl = if chosen == 1 { "Importar 1 proyecto".to_owned() } else { format!("Importar {chosen} proyectos") };
                (lbl, !self.busy && chosen > 0 && can_projects)
            }
            (false, BackupScope::Groups) => {
                let lbl = if chosen == 1 { "Exportar 1 grupo".to_owned() } else { format!("Exportar {chosen} grupos") };
                (lbl, !self.busy && chosen > 0)
            }
            (false, BackupScope::Databases) => {
                let lbl = if chosen == 1 { "Exportar 1 base (.db)".to_owned() } else { format!("Exportar {chosen} bases (.db)") };
                (lbl, !self.busy && chosen > 0)
            }
            (false, BackupScope::Projects) => {
                let lbl = if chosen == 1 { "Exportar 1 proyecto".to_owned() } else { format!("Exportar {chosen} proyectos") };
                (lbl, !self.busy && chosen > 0)
            }
        }
    }

    fn populate_export_rows(&mut self, cx: &mut Context<Self>) {
        self.rows.clear();
        self.error = None;
        let selected = self.preselected.as_ref().filter(|s| !s.is_empty());
        match self.scope {
            BackupScope::Groups => {
                let remote = self.session.is_remote();
                for ns in &self.session.namespaces {
                    let (count, bytes) = self.session.namespace_stats(ns);
                    let detail = if remote {
                        if bytes > 0 {
                            format!("Turso Cloud · {} en disco", format_bytes(bytes))
                        } else {
                            "Turso Cloud".to_owned()
                        }
                    } else {
                        let word = if count == 1 { "base" } else { "bases" };
                        format!("{count} {word} · {}", format_bytes(bytes))
                    };
                    let badge = if remote { Some("Cloud") } else { Some("Carpeta .db") };
                    let mut row = ListRow::new(ns.clone(), detail, badge, metra_ui::form::Tone::Muted, false, ListRowKind::ExportGroup(ns.clone()));
                    if let Some(set) = selected {
                        row.checked = set.contains(ns);
                    }
                    self.rows.push(row);
                }
                cx.notify();
            }
            BackupScope::Databases => {
                let remote = self.session.is_remote();
                let active_ns = self.session.namespace.as_deref().unwrap_or("");
                for db in &self.session.databases {
                    let sz = self.session.database_size(db).map(format_bytes);
                    let detail = if remote {
                        match sz {
                            Some(sz) => format!("Grupo {active_ns} · Turso Cloud · {sz}"),
                            None => format!("Grupo {active_ns} · Turso Cloud"),
                        }
                    } else {
                        format!("Grupo {active_ns} · {}", sz.unwrap_or_else(|| "—".into()))
                    };
                    let badge = if remote { Some("Cloud") } else { Some(".db") };
                    let mut row = ListRow::new(db.clone(), detail, badge, metra_ui::form::Tone::Muted, false, ListRowKind::ExportDb(db.clone()));
                    if let Some(set) = selected {
                        row.checked = set.contains(db);
                    }
                    self.rows.push(row);
                }
                cx.notify();
            }
            BackupScope::Projects => {
                if !self.session.has_metra_tables() {
                    cx.notify();
                    return;
                }
                self.busy = true;
                cx.notify();
                let session = self.session.clone();
                let runtime = self.runtime.clone();
                let preselected = self.preselected.clone().filter(|s| !s.is_empty());
                cx.spawn(async move |this, cx| {
                    let result = crate::comun::on_tokio(&runtime, async move { session.call(|| session.project_list()).await.map_err(|e| e.to_string()) }).await;
                    let _ = this.update(cx, |view, cx| {
                        view.busy = false;
                        match result {
                            Ok(names) => {
                                view.rows = names
                                    .into_iter()
                                    .map(|name| {
                                        let mut row = ListRow::new(name.clone(), String::new(), None, metra_ui::form::Tone::Muted, false, ListRowKind::ExportProject(name.clone()));
                                        if let Some(set) = &preselected {
                                            row.checked = set.contains(&name);
                                        }
                                        row
                                    })
                                    .collect();
                            }
                            Err(error) => view.error = Some(error.into()),
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
    }

    fn choose_import_sources(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();

        let (files, directories, prompt) = match self.scope {
            BackupScope::Groups => (false, true, "Selecciona una o más carpetas de grupo (o un espacio .turso)"),
            BackupScope::Databases => (true, false, "Selecciona bases de datos (.db / .sqlite) o archivos de proyecto"),
            BackupScope::Projects => (true, false, "Selecciona archivos .metra, .dprj, o bases .db / .sqlite"),
        };
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files,
            directories,
            multiple: true,
            prompt: Some(prompt.into()),
        });
        let runtime = self.runtime.clone();
        let cloud_lower = self.session.is_cloud_org();
        let scope = self.scope;

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                let _ = this.update(cx, |view, cx| {
                    view.busy = false;
                    cx.notify();
                });
                return;
            };
            let outcome = crate::comun::on_tokio(&runtime, async move {
                match scope {
                    BackupScope::Groups => discover_groups(paths, cloud_lower).await.map(Discovered::Groups),
                    BackupScope::Databases => discover_databases(paths, cloud_lower).await.map(Discovered::Databases),
                    BackupScope::Projects => Ok(Discovered::Projects(list_project_sources(paths).await)),
                }
            })
            .await;

            let _ = this.update_in(cx, |view, window, cx| {
                view.busy = false;
                match outcome {
                    Ok(Discovered::Groups((groups, errors))) => {
                        let known: Vec<PathBuf> = view
                            .rows
                            .iter()
                            .filter_map(|r| match &r.kind {
                                ListRowKind::ImportGroup(g) => Some(g.source_dir.clone()),
                                _ => None,
                            })
                            .collect();
                        for g in groups {
                            if known.contains(&g.source_dir) {
                                continue;
                            }
                            let word = if g.dbs.len() == 1 { "base" } else { "bases" };
                            let detail = format!("{} · {} {word} · {}", g.source_dir.display(), g.dbs.len(), format_bytes(g.total_bytes));
                            view.rows.push(ListRow::new(
                                g.target_name.clone(),
                                detail,
                                Some("Metra · Carpeta"),
                                metra_ui::form::Tone::Success,
                                false,
                                ListRowKind::ImportGroup(g),
                            ));
                        }
                        if view.rows.len() == 1
                            && let Some(ListRowKind::ImportGroup(g)) = view.rows.first().map(|r| &r.kind)
                        {
                            let name = g.target_name.clone();
                            view.target_name.update(cx, |input, cx| input.set_value(name, window, cx));
                        } else {
                            view.target_name.update(cx, |input, cx| input.set_value("", window, cx));
                        }
                        view.error = (!errors.is_empty()).then(|| errors.join("\n").into());
                    }
                    Ok(Discovered::Databases((dbs, errors))) => {
                        view.apply_discovered_databases(dbs, &errors, window, cx);
                    }
                    Ok(Discovered::Projects((found, errors))) => {
                        for row in found {
                            let duplicate = view.rows.iter().any(|old| match (&old.kind, &row.kind) {
                                (ListRowKind::ImportProject(a), ListRowKind::ImportProject(b)) => same_project_source(a, b),
                                _ => false,
                            });
                            if !duplicate {
                                view.rows.push(row);
                            }
                        }
                        view.error = (!errors.is_empty()).then(|| errors.join("\n").into());
                    }
                    Err(err) => view.error = Some(err.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_discovered_databases(&mut self, mut dbs: Vec<DbSource>, errors: &[String], window: &mut Window, cx: &mut Context<Self>) {
        self.error = (!errors.is_empty()).then(|| errors.join("\n").into());

        // If previously showing single-DB inner preview/budgets and user picks more files, merge seamlessly.
        let mut existing: Vec<DbSource> = if let Some(prev) = self.single_db.take() {
            vec![prev]
        } else {
            self.rows
                .iter()
                .filter_map(|r| match &r.kind {
                    ListRowKind::ImportDb(db) => Some(db.clone()),
                    _ => None,
                })
                .collect()
        };
        for db in dbs.drain(..) {
            if !existing.iter().any(|e| e.path == db.path) {
                existing.push(db);
            }
        }
        self.rows.clear();

        // Single valid DB picked: show 1-line compact header + its inner projects/budgets directly!
        if existing.len() == 1 && existing[0].is_valid() {
            let db = existing.remove(0);
            let target = db.target_name.clone();
            self.target_name.update(cx, |input, cx| input.set_value(target, window, cx));
            let file_name = db.path.file_name().map_or_else(|| db.path.display().to_string(), |n| n.to_string_lossy().into_owned());
            match &db.kind {
                DbSourceKind::Metra { projects, .. } => {
                    for proj in projects {
                        let mut parts = vec![file_name.clone()];
                        if let Some(c) = &proj.client {
                            parts.push(c.clone());
                        }
                        if let Some(t) = proj.budget_total {
                            parts.push(format!("S/ {}", metra_calc::numero::money(t, metra_calc::numero::MONEY)));
                        }
                        self.rows.push(ListRow::new(
                            proj.name.clone(),
                            parts.join(" · "),
                            Some("Metra"),
                            metra_ui::form::Tone::Success,
                            false,
                            ListRowKind::ImportProject(ProjectSource::MetraDb(db.path.clone(), proj.name.clone())),
                        ));
                    }
                }
                DbSourceKind::Delphin { budgets } => {
                    for row in budgets {
                        let detail = format!("{file_name} · {}", budget_summary(row));
                        self.rows.push(ListRow::new(
                            row.name.clone(),
                            detail,
                            Some("Delphin"),
                            metra_ui::form::Tone::Accent,
                            false,
                            ListRowKind::ImportProject(ProjectSource::DelphinDb(db.path.clone(), row.clone())),
                        ));
                    }
                }
                DbSourceKind::ProjectFile { source } => {
                    self.rows.push(ListRow::new(
                        db.target_name.clone(),
                        file_name,
                        Some("Proyecto"),
                        metra_ui::form::Tone::Accent,
                        false,
                        ListRowKind::ImportProject(source.clone()),
                    ));
                }
                DbSourceKind::Invalid { .. } => {}
            }
            self.single_db = Some(db);
            return;
        }

        // Multiple databases (or invalid single): show 1 row per database file!
        self.target_name.update(cx, |input, cx| input.set_value("", window, cx));
        for db in existing {
            let file_name = db.path.file_name().map_or_else(|| db.path.display().to_string(), |n| n.to_string_lossy().into_owned());
            let sz = format_bytes(db.size_bytes);
            let (detail, badge, tone, disabled) = match &db.kind {
                DbSourceKind::Metra { projects, version } => {
                    let ver = version.as_deref().unwrap_or("actual");
                    let word = if projects.len() == 1 { "proyecto" } else { "proyectos" };
                    (format!("{file_name} · v{ver} · {} {word} · {sz}", projects.len()), Some("Metra · Directo"), metra_ui::form::Tone::Success, false)
                }
                DbSourceKind::Delphin { budgets } => {
                    let word = if budgets.len() == 1 { "presupuesto" } else { "presupuestos" };
                    (format!("{file_name} · {} {word} · {sz}", budgets.len()), Some("Delphin · Conversión"), metra_ui::form::Tone::Accent, false)
                }
                DbSourceKind::ProjectFile { .. } => (format!("{file_name} · {sz}"), Some("Proyecto → Base"), metra_ui::form::Tone::Accent, false),
                DbSourceKind::Invalid { reason } => (format!("{file_name} · {reason}"), Some("No compatible"), metra_ui::form::Tone::Danger, true),
            };
            self.rows.push(ListRow::new(db.target_name.clone(), detail, badge, tone, disabled, ListRowKind::ImportDb(db)));
        }
    }

    fn toggle(&mut self, at: usize, checked: bool, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get_mut(at)
            && !row.disabled
        {
            row.checked = checked;
            cx.notify();
        }
    }

    fn matches_filter(row: &ListRow, needle: &str) -> bool {
        needle.is_empty() || row.search_key.contains(needle)
    }

    fn toggle_all(&mut self, cx: &mut Context<Self>) {
        let needle = self.query.read(cx).value().trim().to_lowercase();
        let all = self.rows.iter().filter(|r| !r.disabled && Self::matches_filter(r, &needle)).all(|r| r.checked);
        for row in &mut self.rows {
            if !row.disabled && Self::matches_filter(row, &needle) {
                row.checked = !all;
            }
        }
        cx.notify();
    }

    fn run_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.task == Task::Import {
            self.run_import(window, cx);
        } else {
            self.run_export(window, cx);
        }
    }

    fn run_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.session.clone();
        match self.scope {
            BackupScope::Groups => {
                let mut groups: Vec<GroupSource> = self
                    .rows
                    .iter_mut()
                    .filter(|r| r.checked && !r.disabled)
                    .filter_map(|r| match &r.kind {
                        ListRowKind::ImportGroup(g) => Some(g.clone()),
                        _ => None,
                    })
                    .collect();
                if groups.is_empty() {
                    return;
                }
                if groups.len() == 1 {
                    let typed = self.target_name.read(cx).value().trim().to_owned();
                    if typed.is_empty() {
                        self.error = Some("Escribe un nombre para el grupo destino.".into());
                        cx.notify();
                        return;
                    }
                    groups[0].target_name = typed;
                }
                let move_files = self.move_physical && !session.is_remote();
                self.handoff(window, cx, |home, cx| home.start_import_groups_job(session, groups, move_files, cx));
            }
            BackupScope::Databases => {
                if self.session.namespace.is_none() || !self.session.can_create_database {
                    self.error = Some("Selecciona un grupo con permisos para crear bases de datos.".into());
                    cx.notify();
                    return;
                }
                if let Some(mut single) = self.single_db.take() {
                    let typed = self.target_name.read(cx).value().trim().to_owned();
                    if typed.is_empty() {
                        self.single_db = Some(single);
                        self.error = Some("Escribe un nombre para la base destino.".into());
                        cx.notify();
                        return;
                    }
                    single.target_name = typed;
                    // For Delphin single-DB, filter budgets down to the checked rows.
                    if let DbSourceKind::Delphin { ref mut budgets } = single.kind {
                        let wanted: Vec<BudgetRow> = self
                            .rows
                            .iter()
                            .filter(|r| r.checked)
                            .filter_map(|r| match &r.kind {
                                ListRowKind::ImportProject(ProjectSource::DelphinDb(_, row)) => Some(row.clone()),
                                _ => None,
                            })
                            .collect();
                        if wanted.is_empty() {
                            self.single_db = Some(single);
                            return;
                        }
                        *budgets = wanted;
                    }
                    let move_files = self.move_physical && !session.is_remote();
                    self.handoff(window, cx, |home, cx| home.start_import_databases_job(session, vec![single], move_files, cx));
                    return;
                }
                let dbs: Vec<DbSource> = self
                    .rows
                    .iter()
                    .filter(|r| r.checked && !r.disabled)
                    .filter_map(|r| match &r.kind {
                        ListRowKind::ImportDb(db) if db.is_valid() => Some(db.clone()),
                        _ => None,
                    })
                    .collect();
                if dbs.is_empty() {
                    return;
                }
                let move_files = self.move_physical && !session.is_remote();
                self.handoff(window, cx, |home, cx| home.start_import_databases_job(session, dbs, move_files, cx));
            }
            BackupScope::Projects => {
                if !self.session.has_metra_tables() {
                    self.error = Some("Abre primero una base de datos de Metra para importar proyectos en ella.".into());
                    cx.notify();
                    return;
                }
                let sources: Vec<ProjectSource> = self
                    .rows
                    .iter()
                    .filter(|r| r.checked && !r.disabled)
                    .filter_map(|r| match &r.kind {
                        ListRowKind::ImportProject(s) => Some(s.clone()),
                        _ => None,
                    })
                    .collect();
                if sources.is_empty() {
                    return;
                }
                self.handoff(window, cx, |home, cx| home.start_import_projects_job(session, sources, cx));
            }
        }
    }

    fn run_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.session.clone();
        match self.scope {
            BackupScope::Groups => {
                let wanted: Vec<String> = self
                    .rows
                    .iter()
                    .filter(|r| r.checked)
                    .filter_map(|r| match &r.kind {
                        ListRowKind::ExportGroup(name) => Some(name.clone()),
                        _ => None,
                    })
                    .collect();
                if wanted.is_empty() {
                    return;
                }
                let move_files = self.move_physical && !session.is_remote();
                self.pick_export_folder("Carpeta donde guardar los grupos", window, cx, move |home, folder, cx| {
                    home.start_export_groups_job(session, wanted, folder, move_files, cx);
                });
            }
            BackupScope::Databases => {
                let wanted: Vec<String> = self
                    .rows
                    .iter()
                    .filter(|r| r.checked)
                    .filter_map(|r| match &r.kind {
                        ListRowKind::ExportDb(name) => Some(name.clone()),
                        _ => None,
                    })
                    .collect();
                if wanted.is_empty() {
                    return;
                }
                let move_files = self.move_physical && !session.is_remote();
                self.pick_export_folder("Carpeta donde guardar las bases de datos (.db)", window, cx, move |home, folder, cx| {
                    home.start_export_databases_job(session, wanted, folder, move_files, cx);
                });
            }
            BackupScope::Projects => {
                let Some(scope) = session.current_scope() else {
                    return;
                };
                let wanted: Vec<String> = self
                    .rows
                    .iter()
                    .filter(|r| r.checked)
                    .filter_map(|r| match &r.kind {
                        ListRowKind::ExportProject(name) => Some(name.clone()),
                        _ => None,
                    })
                    .collect();
                if wanted.is_empty() {
                    return;
                }
                let format = self.export_format;
                self.pick_export_folder("Carpeta donde guardar los proyectos", window, cx, move |home, folder, cx| {
                    home.start_export_job(session, scope, wanted, format, ExportTarget::Folder(folder), cx);
                });
            }
        }
    }
}

impl Render for ConversionView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (card, line, quiet, danger, fg, muted_bg) = {
            let theme = cx.theme();
            (theme.background, theme.border, theme.muted_foreground, theme.danger, theme.foreground, theme.secondary)
        };
        let import = self.task == Task::Import;
        let (_, hint) = self.title_and_hint();
        let header = div().flex_none().text_xs().text_color(quiet).child(hint);

        let needle = self.query.read(cx).value().trim().to_lowercase();
        let total = self.rows.len();
        let chosen = self.rows.iter().filter(|r| !r.disabled && r.checked).count();
        let enabled_total = self.rows.iter().filter(|r| !r.disabled).count();
        let shown_enabled = self.rows.iter().filter(|r| !r.disabled && Self::matches_filter(r, &needle)).count();
        let all_visible_checked = shown_enabled > 0
            && self
                .rows
                .iter()
                .filter(|r| !r.disabled && Self::matches_filter(r, &needle))
                .all(|r| r.checked);

        let toggle_label = if all_visible_checked { "Desmarcar" } else { "Marcar todos" };
        let counter_text = format!("{chosen}/{enabled_total}");

        let pick_label = match self.scope {
            BackupScope::Groups => "Elegir carpeta(s)…",
            BackupScope::Databases => "Elegir .db / .sqlite…",
            BackupScope::Projects => "Elegir archivos…",
        };

        let toolbar = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .when(import, |row| {
                row.child(
                    Button::new("conv-pick")
                        .outline()
                        .small()
                        .icon(IconName::FolderOpen)
                        .label(pick_label)
                        .disabled(self.busy)
                        .on_click(cx.listener(|view, _, window, cx| view.choose_import_sources(window, cx))),
                )
            })
            .when(!import && self.scope == BackupScope::Projects, |row| {
                row.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .p_0p5()
                        .rounded_md()
                        .bg(card)
                        .border_1()
                        .border_color(line)
                        .child(
                            Button::new("exp-fmt-metra")
                                .xsmall()
                                .label("Metra (.metra)")
                                .when(self.export_format == ExportFormat::Metra, |b| b.primary())
                                .when(self.export_format != ExportFormat::Metra, |b| b.ghost())
                                .disabled(self.busy)
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.export_format = ExportFormat::Metra;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("exp-fmt-delphin")
                                .xsmall()
                                .label("Delphin (.dprj)")
                                .when(self.export_format == ExportFormat::Delphin, |b| b.primary())
                                .when(self.export_format != ExportFormat::Delphin, |b| b.ghost())
                                .disabled(self.busy)
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.export_format = ExportFormat::Delphin;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when(!import && self.scope != BackupScope::Projects, |row| {
                let ns = self.session.namespace.as_deref().unwrap_or("—");
                let text = if self.scope == BackupScope::Groups {
                    "Carpeta destino: <carpeta>/<grupo>/<base>.db".to_owned()
                } else {
                    format!("Grupo «{ns}» → carpeta destino/<base>.db")
                };
                row.child(div().text_xs().text_color(quiet).truncate().child(text))
            })
            .when(!self.rows.is_empty(), |row| {
                row.child(
                    div()
                        .flex_1()
                        .min_w(px(120.))
                        .child(Input::new(&self.query).small().cleanable(true).prefix(Icon::new(IconName::Search).small()).disabled(self.busy)),
                )
                .child(
                    Button::new("conv-all")
                        .ghost()
                        .small()
                        .icon(IconName::CircleCheck)
                        .label(toggle_label)
                        .disabled(self.busy || shown_enabled == 0)
                        .on_click(cx.listener(|view, _, _, cx| view.toggle_all(cx))),
                )
                .child(metra_ui::form::pill_toned(counter_text, metra_ui::form::Tone::Muted, cx))
            })
            .when(self.rows.is_empty(), |row| row.child(div().flex_1()));

        // Compact single-line target-name strip (replaces big banners + giant card) when 1 Group or 1 DB is picked.
        let single_target_strip: Option<Div> = if import && self.scope == BackupScope::Groups && self.rows.len() == 1 {
            let (tag, detail) = match &self.rows[0].kind {
                ListRowKind::ImportGroup(g) => (
                    format!("Metra · {} {}", g.dbs.len(), if g.dbs.len() == 1 { "base" } else { "bases" }),
                    format_bytes(g.total_bytes),
                ),
                _ => (String::new(), String::new()),
            };
            Some(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_1p5()
                    .bg(card)
                    .border_1()
                    .border_color(line)
                    .rounded_lg()
                    .child(div().text_xs().font_medium().text_color(quiet).flex_none().child("Grupo destino:"))
                    .child(div().flex_1().min_w(px(140.)).child(Input::new(&self.target_name).small().disabled(self.busy)))
                    .child(metra_ui::form::pill_toned(tag, metra_ui::form::Tone::Success, cx))
                    .child(div().text_xs().text_color(quiet).flex_none().child(detail)),
            )
        } else if import && self.scope == BackupScope::Databases && let Some(db) = &self.single_db {
            let ns = self.session.namespace.as_deref().unwrap_or("grupo");
            let (tag, tone) = match &db.kind {
                DbSourceKind::Metra { .. } => ("Metra · Copia directa", metra_ui::form::Tone::Success),
                DbSourceKind::Delphin { .. } => ("Delphin · Conversión", metra_ui::form::Tone::Accent),
                DbSourceKind::ProjectFile { .. } => ("Proyecto → Base", metra_ui::form::Tone::Accent),
                DbSourceKind::Invalid { .. } => ("Inválido", metra_ui::form::Tone::Danger),
            };
            let sz = format_bytes(db.size_bytes);
            Some(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_1p5()
                    .bg(card)
                    .border_1()
                    .border_color(line)
                    .rounded_lg()
                    .child(div().text_xs().font_medium().text_color(quiet).flex_none().child(format!("En «{ns}»:")))
                    .child(div().flex_1().min_w(px(140.)).child(Input::new(&self.target_name).small().disabled(self.busy)))
                    .child(metra_ui::form::pill_toned(tag, tone, cx))
                    .child(div().text_xs().text_color(quiet).flex_none().child(sz)),
            )
        } else {
            None
        };

        let is_single_metra_preview = import && self.scope == BackupScope::Databases && self.single_db.as_ref().is_some_and(|d| matches!(d.kind, DbSourceKind::Metra { .. }));

        let mut list = div().id("conversion-items").flex_1().min_h_0().w_full().flex().flex_col().overflow_y_scroll();
        if self.rows.is_empty() {
            let empty = if self.busy {
                "Cargando…"
            } else if is_single_metra_preview {
                "Esta base de Metra está vacía (sin proyectos). Se incorporará lista con sus catálogos."
            } else if import {
                match self.scope {
                    BackupScope::Groups => "Elige una o más carpetas de grupo (o una carpeta .turso completa) para importarlas.",
                    BackupScope::Databases => "Elige uno o varios archivos .db / .sqlite. Metra detectará su origen automáticamente.",
                    BackupScope::Projects => "Elige uno o varios archivos .metra, .dprj, o bases .db / .sqlite.",
                }
            } else {
                match self.scope {
                    BackupScope::Groups => "No hay grupos en este espacio.",
                    BackupScope::Databases => "No hay bases de datos en el grupo activo.",
                    BackupScope::Projects => "Esta base de datos no tiene proyectos.",
                }
            };
            list = list.child(div().p_6().text_color(quiet).child(empty));
        } else {
            let mut shown = 0usize;
            for (at, row) in self.rows.iter().enumerate() {
                if !Self::matches_filter(row, &needle) {
                    continue;
                }
                shown += 1;
                let checked = row.checked;
                let clickable = !self.busy && !row.disabled && !is_single_metra_preview;
                list = list.child(
                    div()
                        .id(("conv-row", at))
                        .flex()
                        .items_center()
                        .gap_2p5()
                        .px_3p5()
                        .py_2()
                        .border_b_1()
                        .border_color(line)
                        .when(row.disabled, |r| r.opacity(0.6).bg(muted_bg.opacity(0.35)))
                        .when(clickable, |r| {
                            r.cursor_pointer()
                                .map(|r| crate::comun::estilo::row::hoverable(r, false, cx))
                                .on_click(cx.listener(move |view, _, _, cx| view.toggle(at, !checked, cx)))
                        })
                        .when(!is_single_metra_preview, |r| {
                            r.child(
                                Checkbox::new(("conv-item", at))
                                    .checked(checked)
                                    .disabled(self.busy || row.disabled)
                                    .on_click(cx.listener(move |view, next: &bool, _, cx| {
                                        cx.stop_propagation();
                                        view.toggle(at, *next, cx);
                                    })),
                            )
                        })
                        .when(is_single_metra_preview, |r| r.child(Icon::new(IconName::FolderClosed).small().text_color(quiet)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(div().font_semibold().truncate().child(row.name.clone()))
                                .when(!row.detail.is_empty(), |t| t.child(div().text_xs().text_color(quiet).truncate().child(row.detail.clone()))),
                        )
                        .when_some(row.badge, |r, tag| r.child(metra_ui::form::pill_toned(tag, row.tone, cx))),
                );
            }
            if shown == 0 && total > 0 {
                list = list.child(div().p_6().text_color(quiet).child("Ningún elemento coincide con la búsqueda."));
            }
        }

        div()
            .w_full()
            .h(px(420.))
            .flex()
            .flex_col()
            .gap_2p5()
            .text_color(fg)
            .text_sm()
            .child(header)
            .child(toolbar)
            .children(single_target_strip)
            .child(div().flex_1().min_h_0().flex().flex_col().bg(card).border_1().border_color(line).rounded_xl().overflow_hidden().child(list))
            .when_some(self.error.clone(), |page, error| {
                page.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_start()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .border_1()
                        .border_color(danger.opacity(0.5))
                        .text_xs()
                        .text_color(danger)
                        .child(Icon::new(IconName::TriangleAlert).size_4().flex_none())
                        .child(div().flex_1().min_w_0().child(error)),
                )
            })
    }
}

enum Discovered {
    Groups((Vec<GroupSource>, Vec<String>)),
    Databases((Vec<DbSource>, Vec<String>)),
    Projects((Vec<ListRow>, Vec<String>)),
}

impl Home {
    pub(crate) fn is_plugin_busy(&self) -> bool {
        self.status.busy || self.plugin_progress.is_some()
    }

    /// Opens the Import dialog directly on the chosen [`BackupScope`].
    pub(crate) fn open_import(&mut self, scope: BackupScope, window: &mut Window, cx: &mut Context<Self>) {
        self.open_conversion(Task::Import, scope, window, cx);
    }

    /// Opens the Export dialog directly on the chosen [`BackupScope`].
    pub(crate) fn open_export(&mut self, scope: BackupScope, window: &mut Window, cx: &mut Context<Self>) {
        self.open_conversion(Task::Export, scope, window, cx);
    }

    fn open_conversion(&mut self, task: Task, scope: BackupScope, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_plugin_busy() {
            return;
        }
        let Some(session) = self.session.clone() else {
            return;
        };
        if task == Task::Export && session.namespaces.is_empty() && !session.has_metra_tables() {
            return;
        }
        if task == Task::Import && !session.may_manage_projects() {
            return;
        }
        let runtime = self.runtime.clone();
        let home = cx.entity().downgrade();
        let preselected = (task == Task::Export).then(|| match scope {
            BackupScope::Groups => self.selected_namespaces.clone(),
            BackupScope::Databases => self.selected_databases.clone(),
            BackupScope::Projects => self.selected_projects.clone(),
        }).filter(|set| !set.is_empty());
        let view = cx.new(|cx| ConversionView::new(task, scope, session, runtime, home, preselected, window, cx));
        window.open_dialog(cx, move |modal, _, cx| {
            let state = view.read(cx);
            let (title, _) = state.title_and_hint();
            let (go_label, go_enabled) = state.action_state(cx);
            let show_move_toggle = state.show_move_toggle();
            let move_physical = state.move_physical;
            let busy = state.busy;
            let import = state.task == Task::Import;
            let go_icon = if import { metra_ui::estilo::icons::IMPORT } else { metra_ui::estilo::icons::EXPORT };
            let move_label = if import { "Mover físicamente (quitar del origen)" } else { "Mover físicamente (quitar de este espacio)" };
            let quiet = cx.theme().muted_foreground;

            let toggle_view = view.clone();
            let run_view = view.clone();
            let footer = DialogFooter::new()
                .when(show_move_toggle, |row| {
                    row.child(
                        Checkbox::new("conv-move-physical")
                            .label(move_label)
                            .checked(move_physical)
                            .disabled(busy)
                            .on_click(move |next: &bool, _, cx| {
                                toggle_view.update(cx, |v, cx| {
                                    v.move_physical = *next;
                                    cx.notify();
                                });
                            }),
                    )
                })
                .when(busy, |row| row.child(div().text_xs().text_color(quiet).child("Trabajando…")))
                .child(div().flex_1())
                .child(Button::new("conv-cancel").outline().label("Cancelar").disabled(busy).on_click(|_, window, cx| window.close_dialog(cx)))
                .child(
                    Button::new("conv-go")
                        .primary()
                        .icon(go_icon)
                        .label(go_label)
                        .disabled(!go_enabled)
                        .on_click(move |_, window, cx| {
                            run_view.update(cx, |v, cx| v.run_action(window, cx));
                        }),
                );

            modal.title(title).w(px(740.)).child(view.clone()).footer(footer)
        });
    }

    /// Exports a self-contained `.db` copy of database `db_name` from the Databases list menu.
    pub(crate) fn export_database_file(&mut self, db_name: String, cx: &mut Context<Self>) {
        if self.is_plugin_busy() {
            return;
        }
        let Some(session) = self.session.clone() else {
            return;
        };
        let suggested = format!("{}.db", safe_name(&db_name));
        let receiver = cx.prompt_for_new_path(&crate::comun::documents_folder(), Some(&suggested));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut path))) = receiver.await else {
                return;
            };
            if path.extension().is_none() {
                path.set_extension("db");
            }
            let _ = this.update(cx, |home, cx| {
                if home.is_plugin_busy() || home.session.is_none() {
                    return;
                }
                home.start_export_single_database_job(session, db_name, path, cx);
            });
        })
        .detach();
    }

    /// Exports an entire group folder (`<dest>/<group>/<db>.db`) from the Grupos list menu.
    pub(crate) fn export_group_folder(&mut self, group_name: String, cx: &mut Context<Self>) {
        if self.is_plugin_busy() {
            return;
        }
        let Some(session) = self.session.clone() else {
            return;
        };
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Carpeta destino donde guardar el grupo".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(folder) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |home, cx| {
                if home.is_plugin_busy() || home.session.is_none() {
                    return;
                }
                home.start_export_groups_job(session, vec![group_name], folder, false, cx);
            });
        })
        .detach();
    }

    /// Exports the currently open project tab to `.metra` or `.dprj`.
    pub(crate) fn export_open_project(&mut self, format: ExportFormat, cx: &mut Context<Self>) {
        let Some(name) = self.open_project_name().map(str::to_owned) else {
            return;
        };
        let Some(scope) = self.active_scope.clone().or_else(|| self.session.as_ref().and_then(|s| s.current_scope())) else {
            return;
        };
        self.export_project_in_scope(name, scope, format, cx);
    }

    fn export_project_in_scope(&mut self, name: String, scope: DbScope, format: ExportFormat, cx: &mut Context<Self>) {
        if self.is_plugin_busy() {
            return;
        }
        let Some(session) = self.session.clone() else {
            return;
        };
        let ext = format.ext();
        let suggested = format!("{}.{ext}", safe_name(&name));
        let receiver = cx.prompt_for_new_path(&crate::comun::documents_folder(), Some(&suggested));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut path))) = receiver.await else {
                return;
            };
            if path.extension().is_none() {
                path.set_extension(ext);
            }
            let _ = this.update(cx, |home, cx| {
                if home.is_plugin_busy() || home.session.is_none() {
                    return;
                }
                home.start_export_job(session, scope, vec![name], format, ExportTarget::File(path), cx);
            });
        })
        .detach();
    }

    /// Cancels an active background import/export job.
    pub(crate) fn cancel_plugin_job(&mut self, cx: &mut Context<Self>) {
        if let Some(flag) = &self.plugin_cancel {
            flag.store(true, Ordering::Relaxed);
            self.plugin_progress = Some("Cancelando…".into());
            cx.notify();
        }
    }

    fn start_import_groups_job(&mut self, mut session: ServerSession, groups: Vec<GroupSource>, move_files: bool, cx: &mut Context<Self>) {
        let total = groups.len();
        let cancel = Arc::new(AtomicBool::new(false));
        self.plugin_cancel = Some(cancel.clone());
        let initial = format!("Importando 0/{total} grupos");
        self.plugin_progress = Some(initial.clone().into());
        self.status.say(initial);
        cx.notify();

        let runtime = self.runtime.clone();
        let worker_rt = runtime.clone();
        let home = cx.entity().downgrade();
        let (progress_tx, progress_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let worker_cancel = cancel.clone();

        let worker = crate::comun::on_tokio(&runtime, async move {
            let mut imported_groups = 0usize;
            let mut imported_dbs = 0usize;
            let mut first_error: Option<String> = None;
            let mut first_ns: Option<String> = None;

            for (idx, group) in groups.into_iter().enumerate() {
                if worker_cancel.load(Ordering::Relaxed) {
                    break;
                }
                let _ = progress_tx.send(format!("Importando grupo {}/{total}: {}", idx + 1, group.target_name));
                if !session.is_remote() {
                    let db_pairs: Vec<(String, PathBuf)> = group.dbs.iter().map(|d| (d.slug.clone(), d.path.clone())).collect();
                    match session.import_local_namespace_from_dir(&group.source_dir, group.target_name, &db_pairs, move_files).await {
                        Ok((ns_name, db_count)) => {
                            if first_ns.is_none() {
                                first_ns = Some(ns_name);
                            }
                            imported_groups += 1;
                            imported_dbs += db_count;
                        }
                        Err(err) => {
                            if first_error.is_none() {
                                first_error = Some(err.to_string());
                            }
                        }
                    }
                } else {
                    if let Err(err) = session.create_namespace(group.target_name.clone()).await {
                        if first_error.is_none() {
                            first_error = Some(err.to_string());
                        }
                        continue;
                    }
                    let ns_name = session.namespace.clone().unwrap_or(group.target_name);
                    if first_ns.is_none() {
                        first_ns = Some(ns_name);
                    }
                    imported_groups += 1;
                    for db in group.dbs {
                        if worker_cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        if let Err(err) = session.create_database(db.slug.clone()).await {
                            if first_error.is_none() {
                                first_error = Some(err.to_string());
                            }
                            continue;
                        }
                        imported_dbs += 1;
                        for proj_name in db.projects {
                            if worker_cancel.load(Ordering::Relaxed) {
                                break;
                            }
                            if let Ok(file) = metra_transferencia::export_project_from_file(&db.path, &proj_name).await {
                                let _ = session.import_project_file(file).await;
                            }
                        }
                    }
                }
            }
            let _ = worker_rt.spawn_blocking(metra_ui::files::trim_working_set).await;
            drop(progress_tx);
            let msg = format!("Importados {imported_groups} grupo(s) ({imported_dbs} bases).");
            Ended::CatalogChanged {
                message: msg,
                warning: first_error,
                select_namespace: first_ns,
                select_database: None,
                show_side: Some(Side::Databases),
            }
        });
        Self::attach_worker(home, cancel, worker, progress_rx, cx);
    }

    fn start_import_databases_job(&mut self, mut session: ServerSession, dbs: Vec<DbSource>, move_files: bool, cx: &mut Context<Self>) {
        let total = dbs.len();
        let cancel = Arc::new(AtomicBool::new(false));
        self.plugin_cancel = Some(cancel.clone());
        let initial = format!("Importando 0/{total} bases");
        self.plugin_progress = Some(initial.clone().into());
        self.status.say(initial);
        cx.notify();

        let runtime = self.runtime.clone();
        let worker_rt = runtime.clone();
        let home = cx.entity().downgrade();
        let (progress_tx, progress_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let worker_cancel = cancel.clone();

        let worker = crate::comun::on_tokio(&runtime, async move {
            let active_ns = session.namespace.clone();
            let mut imported = 0usize;
            let mut last_db: Option<String> = None;
            let mut first_error: Option<String> = None;

            for (idx, db) in dbs.into_iter().enumerate() {
                if worker_cancel.load(Ordering::Relaxed) {
                    break;
                }
                let seen = idx + 1;
                let _ = progress_tx.send(format!("Importando {seen}/{total}: {}", db.target_name));
                match db.kind {
                    DbSourceKind::Metra { projects, .. } => {
                        if !session.is_remote() {
                            match session.import_local_metra_database(&db.path, db.target_name, move_files).await {
                                Ok(name) => {
                                    imported += 1;
                                    last_db = Some(name);
                                }
                                Err(err) => {
                                    if first_error.is_none() {
                                        first_error = Some(err.to_string());
                                    }
                                }
                            }
                        } else {
                            match session.create_database(db.target_name.clone()).await {
                                Ok(()) => {
                                    let created = session.database.clone().unwrap_or(db.target_name);
                                    imported += 1;
                                    last_db = Some(created.clone());
                                    for (pi, proj) in projects.into_iter().enumerate() {
                                        if worker_cancel.load(Ordering::Relaxed) {
                                            break;
                                        }
                                        let _ = progress_tx.send(format!("Subiendo «{created}» {seen}/{total} ({})", pi + 1));
                                        match metra_transferencia::export_project_from_file(&db.path, &proj.name).await {
                                            Ok(file) => {
                                                if let Err(err) = session.import_project_file(file).await
                                                    && first_error.is_none()
                                                {
                                                    first_error = Some(err.to_string());
                                                }
                                            }
                                            Err(err) => {
                                                if first_error.is_none() {
                                                    first_error = Some(crate::comun::errores::SessionError::from(err).to_string());
                                                }
                                            }
                                        }
                                    }
                                }
                                Err(err) => {
                                    if first_error.is_none() {
                                        first_error = Some(err.to_string());
                                    }
                                }
                            }
                        }
                    }
                    DbSourceKind::Delphin { budgets } => {
                        if let Err(err) = session.create_database(db.target_name.clone()).await {
                            if first_error.is_none() {
                                first_error = Some(err.to_string());
                            }
                            continue;
                        }
                        let created = session.database.clone().unwrap_or(db.target_name);
                        imported += 1;
                        last_db = Some(created.clone());
                        let path = db.path.clone();
                        let b_total = budgets.len();
                        let tx_clone = progress_tx.clone();
                        let cancel_clone = worker_cancel.clone();
                        let mut session_for_block = session.clone();
                        let res = worker_rt
                            .spawn_blocking(move || {
                                let handle = tokio::runtime::Handle::current();
                                let Ok(base) = Delphin::open(&path) else {
                                    return (Some(format!("No se pudo leer {}", path.display())), session_for_block);
                                };
                                let mut block_err: Option<String> = None;
                                for (bi, row) in budgets.iter().enumerate() {
                                    if cancel_clone.load(Ordering::Relaxed) {
                                        break;
                                    }
                                    let _ = tx_clone.send(format!("Convirtiendo «{created}» {}/{b_total}", bi + 1));
                                    match base.read(row).map_err(|e| e.to_string()).map(|r| to_metra::convert(&r).0) {
                                        Ok(file) => {
                                            if let Err(err) = handle.block_on(session_for_block.import_project_file(file))
                                                && block_err.is_none()
                                            {
                                                block_err = Some(err.to_string());
                                            }
                                        }
                                        Err(err) => {
                                            if block_err.is_none() {
                                                block_err = Some(err);
                                            }
                                        }
                                    }
                                }
                                drop(base);
                                metra_ui::files::trim_working_set();
                                (block_err, session_for_block)
                            })
                            .await;
                        if let Ok((err_opt, updated_session)) = res {
                            session = updated_session;
                            if first_error.is_none() {
                                first_error = err_opt;
                            }
                        }
                    }
                    DbSourceKind::ProjectFile { source } => {
                        if let Err(err) = session.create_database(db.target_name.clone()).await {
                            if first_error.is_none() {
                                first_error = Some(err.to_string());
                            }
                            continue;
                        }
                        let created = session.database.clone().unwrap_or(db.target_name);
                        imported += 1;
                        last_db = Some(created);
                        let file_res = match &source {
                            ProjectSource::MetraFile(p) => read_metra_file(p),
                            ProjectSource::DelphinDprj(p) => read_dprj_file(p),
                            _ => Err("Origen inválido.".into()),
                        };
                        match file_res {
                            Ok(file) => {
                                if let Err(err) = session.import_project_file(file).await
                                    && first_error.is_none()
                                {
                                    first_error = Some(err.to_string());
                                }
                            }
                            Err(err) => {
                                if first_error.is_none() {
                                    first_error = Some(err);
                                }
                            }
                        }
                    }
                    DbSourceKind::Invalid { reason } => {
                        if first_error.is_none() {
                            first_error = Some(reason);
                        }
                    }
                }
            }

            let _ = worker_rt.spawn_blocking(metra_ui::files::trim_working_set).await;
            drop(progress_tx);
            if total == 1
                && imported == 1
                && let Some(name) = last_db.clone()
            {
                let msg = t!("side.imported_database", name = name).to_string();
                Ended::DatabaseImported { name, message: msg, warning: first_error }
            } else {
                let msg = format!("Importadas {imported} base(s) de datos.");
                Ended::CatalogChanged {
                    message: msg,
                    warning: first_error,
                    select_namespace: active_ns,
                    select_database: last_db,
                    show_side: Some(Side::Databases),
                }
            }
        });
        Self::attach_worker(home, cancel, worker, progress_rx, cx);
    }

    fn start_export_groups_job(&mut self, mut session: ServerSession, groups: Vec<String>, dest_parent: PathBuf, move_files: bool, cx: &mut Context<Self>) {
        let total = groups.len();
        let cancel = Arc::new(AtomicBool::new(false));
        self.plugin_cancel = Some(cancel.clone());
        let initial = format!("Exportando 0/{total} grupos");
        self.plugin_progress = Some(initial.clone().into());
        self.status.say(initial);
        cx.notify();

        let runtime = self.runtime.clone();
        let home = cx.entity().downgrade();
        let (progress_tx, progress_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let worker_cancel = cancel.clone();

        let worker = crate::comun::on_tokio(&runtime, async move {
            let mut exported_groups = 0usize;
            let mut exported_dbs = 0usize;
            let mut first_error: Option<String> = None;

            for (idx, group) in groups.into_iter().enumerate() {
                if worker_cancel.load(Ordering::Relaxed) {
                    break;
                }
                let _ = progress_tx.send(format!("Exportando grupo {}/{total}: {group}", idx + 1));
                match session.export_namespace_to_dir(&group, &dest_parent, move_files).await {
                    Ok(count) => {
                        exported_groups += 1;
                        exported_dbs += count;
                    }
                    Err(err) => {
                        if first_error.is_none() {
                            first_error = Some(err.to_string());
                        }
                    }
                }
            }
            drop(progress_tx);
            let msg = format!("Exportados {exported_groups} grupo(s) ({exported_dbs} bases) en {}.", dest_parent.display());
            if move_files {
                Ended::CatalogChanged {
                    message: msg,
                    warning: first_error,
                    select_namespace: None,
                    select_database: None,
                    show_side: Some(Side::Namespaces),
                }
            } else {
                Ended::Said(match first_error {
                    Some(err) => format!("{msg} ({err})"),
                    None => msg,
                })
            }
        });
        Self::attach_worker(home, cancel, worker, progress_rx, cx);
    }

    fn start_export_databases_job(&mut self, mut session: ServerSession, dbs: Vec<String>, dest_dir: PathBuf, move_files: bool, cx: &mut Context<Self>) {
        let total = dbs.len();
        let cancel = Arc::new(AtomicBool::new(false));
        self.plugin_cancel = Some(cancel.clone());
        let initial = format!("Exportando 0/{total} bases");
        self.plugin_progress = Some(initial.clone().into());
        self.status.say(initial);
        cx.notify();

        let runtime = self.runtime.clone();
        let home = cx.entity().downgrade();
        let (progress_tx, progress_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let worker_cancel = cancel.clone();

        let worker = crate::comun::on_tokio(&runtime, async move {
            let active_ns = session.namespace.clone();
            let mut exported = 0usize;
            let mut first_error: Option<String> = None;

            for (idx, db) in dbs.into_iter().enumerate() {
                if worker_cancel.load(Ordering::Relaxed) {
                    break;
                }
                let _ = progress_tx.send(format!("Exportando base {}/{total}: {db}", idx + 1));
                let dest = free_path(&dest_dir, &db, "db");
                match session.export_database_file(&db, &dest, move_files).await {
                    Ok(()) => exported += 1,
                    Err(err) => {
                        if first_error.is_none() {
                            first_error = Some(err.to_string());
                        }
                    }
                }
            }
            drop(progress_tx);
            let msg = format!("Exportadas {exported} base(s) en {}.", dest_dir.display());
            if move_files {
                Ended::CatalogChanged {
                    message: msg,
                    warning: first_error,
                    select_namespace: active_ns,
                    select_database: None,
                    show_side: Some(Side::Databases),
                }
            } else {
                Ended::Said(match first_error {
                    Some(err) => format!("{msg} ({err})"),
                    None => msg,
                })
            }
        });
        Self::attach_worker(home, cancel, worker, progress_rx, cx);
    }

    fn start_export_single_database_job(&mut self, mut session: ServerSession, db_name: String, dest: PathBuf, cx: &mut Context<Self>) {
        let cancel = Arc::new(AtomicBool::new(false));
        self.plugin_cancel = Some(cancel.clone());
        let initial = format!("Exportando copia de «{db_name}»…");
        self.plugin_progress = Some(initial.clone().into());
        self.status.say(initial);
        cx.notify();

        let runtime = self.runtime.clone();
        let home = cx.entity().downgrade();
        let (_, progress_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let worker = crate::comun::on_tokio(&runtime, async move {
            match session.export_database_copy(&db_name, &dest).await {
                Ok(()) => Ended::Said(t!("side.exported_database", name = db_name, path = dest.display().to_string()).to_string()),
                Err(err) => Ended::Said(format!("No se pudo exportar «{db_name}»: {err}")),
            }
        });
        Self::attach_worker(home, cancel, worker, progress_rx, cx);
    }

    /// Runs a project import job in the background on `Home`.
    fn start_import_projects_job(&mut self, mut session: ServerSession, sources: Vec<ProjectSource>, cx: &mut Context<Self>) {
        let total = sources.len();
        let cancel = Arc::new(AtomicBool::new(false));
        self.plugin_cancel = Some(cancel.clone());
        let initial = format!("Importando 0/{total}");
        self.plugin_progress = Some(initial.clone().into());
        self.status.say(initial);
        cx.notify();

        let runtime = self.runtime.clone();
        let worker_rt = runtime.clone();
        let home = cx.entity().downgrade();
        let (progress_tx, progress_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let worker_cancel = cancel.clone();
        let worker = crate::comun::on_tokio(&runtime, async move {
            worker_rt
                .spawn_blocking(move || {
                    let handle = tokio::runtime::Handle::current();
                    let (mut count, mut failed) = (0usize, 0usize);
                    let mut first_error: Option<String> = None;
                    let mut opened: Option<(PathBuf, Result<Delphin, String>)> = None;
                    for (idx, source) in sources.into_iter().enumerate() {
                        if worker_cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        let seen = idx + 1;
                        let _ = progress_tx.send(format!("Importando {seen}/{total}"));
                        let load_file = |opened: &mut Option<(PathBuf, Result<Delphin, String>)>| match &source {
                            ProjectSource::MetraFile(path) => read_metra_file(path),
                            ProjectSource::MetraDb(path, name) => handle
                                .block_on(metra_transferencia::export_project_from_file(path, name))
                                .map_err(|e| crate::comun::errores::SessionError::from(e).to_string()),
                            ProjectSource::DelphinDprj(path) => read_dprj_file(path),
                            ProjectSource::DelphinDb(path, row) => {
                                if opened.as_ref().is_none_or(|(open, _)| open != path) {
                                    *opened = Some((path.clone(), Delphin::open(path).map_err(|e| format!("No se pudo leer {}: {e}", path.display()))));
                                }
                                match opened.as_ref().map(|(_, base)| base) {
                                    Some(Ok(base)) => base.read(row).map_err(|e| format!("No se pudo leer {}: {e}", path.display())).map(|read| to_metra::convert(&read).0),
                                    Some(Err(error)) => Err(error.clone()),
                                    None => Err(format!("No se pudo leer {}: no es una base de Delphin", path.display())),
                                }
                            }
                        };
                        match load_file(&mut opened) {
                            Ok(file) => {
                                let first_try = handle.block_on(session.import_project_file(file));
                                let done = match first_try {
                                    Err(error) if error.expired() && handle.block_on(session.renew()) => match load_file(&mut opened) {
                                        Ok(retry_file) => handle.block_on(session.import_project_file(retry_file)),
                                        Err(_) => Err(error),
                                    },
                                    done => done,
                                };
                                match done {
                                    Ok(_) => count += 1,
                                    Err(error) => {
                                        failed += 1;
                                        tracing::warn!("conversion import [#{seen}]: {error}");
                                        if first_error.is_none() {
                                            first_error = Some(format!("[#{seen}] {error}"));
                                        }
                                    }
                                }
                            }
                            Err(error) => {
                                failed += 1;
                                tracing::warn!("conversion read [#{seen}]: {error}");
                                if first_error.is_none() {
                                    first_error = Some(error);
                                }
                            }
                        }
                    }
                    drop(opened);
                    drop(progress_tx);
                    metra_ui::files::trim_working_set();
                    let stopped = if worker_cancel.load(Ordering::Relaxed) {
                        Some("Importación cancelada.".to_owned())
                    } else {
                        (failed > 0).then(|| {
                            let detail = first_error.unwrap_or_default();
                            if failed == 1 { detail } else { format!("{failed} fallaron; primero: {detail}") }
                        })
                    };
                    Ended::Imported(count, stopped)
                })
                .await
                .unwrap_or(Ended::Imported(0, None))
        });
        Self::attach_worker(home, cancel, worker, progress_rx, cx);
    }

    /// Unified background export engine used by both the batch picker window and the open project menu.
    fn start_export_job(&mut self, session: ServerSession, scope: DbScope, wanted: Vec<String>, format: ExportFormat, target: ExportTarget, cx: &mut Context<Self>) {
        let total = wanted.len();
        let cancel = Arc::new(AtomicBool::new(false));
        self.plugin_cancel = Some(cancel.clone());
        let initial = format!("Exportando 0/{total}");
        self.plugin_progress = Some(initial.clone().into());
        self.status.say(initial);
        cx.notify();

        let runtime = self.runtime.clone();
        let worker_rt = runtime.clone();
        let home = cx.entity().downgrade();
        let (progress_tx, progress_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let worker_cancel = cancel.clone();
        let worker = crate::comun::on_tokio(&runtime, async move {
            worker_rt
                .spawn_blocking(move || {
                    let (mut written, mut failed) = (0usize, Vec::new());
                    let handle = tokio::runtime::Handle::current();
                    let ext = format.ext();
                    for (idx, name) in wanted.iter().enumerate() {
                        if worker_cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        let _ = progress_tx.send(format!("Exportando {}/{total}", idx + 1));
                        let dest = match &target {
                            ExportTarget::Folder(folder) => free_path(folder, name, ext),
                            ExportTarget::File(path) => path.clone(),
                        };
                        let done = match format {
                            ExportFormat::Metra => handle
                                .block_on(session.call(|| session.export_project_in_scope(&scope, name)))
                                .map_err(|e| format!("{name}: {e}"))
                                .and_then(|bytes| {
                                    metra_ui::files::write_whole(&dest, &bytes).map_err(|e| format!("No se pudo escribir {}: {e}", dest.display()))
                                }),
                            ExportFormat::Delphin => handle
                                .block_on(session.call(|| session.export_project_file_in_scope(&scope, name)))
                                .map_err(|e| format!("{name}: {e}"))
                                .and_then(|file| dprj::write(&file, &dest).map(|_| ())),
                        };
                        match done {
                            Ok(()) => written += 1,
                            Err(error) => failed.push(error),
                        }
                    }
                    drop(wanted);
                    drop(progress_tx);
                    metra_ui::files::trim_working_set();
                    let display_target = match &target {
                        ExportTarget::Folder(p) | ExportTarget::File(p) => p,
                    };
                    let summary = if worker_cancel.load(Ordering::Relaxed) {
                        format!("Exportación cancelada ({written} guardados en {}).", display_target.display())
                    } else {
                        exported_summary(written, display_target, &failed)
                    };
                    Ended::Said(summary)
                })
                .await
                .unwrap_or_else(|_| Ended::Said("Exportación cancelada.".to_owned()))
        });
        Self::attach_worker(home, cancel, worker, progress_rx, cx);
    }

    fn attach_worker(
        home: WeakEntity<Home>,
        cancel: Arc<AtomicBool>,
        worker: impl std::future::Future<Output = Ended> + 'static,
        mut progress_rx: tokio::sync::mpsc::UnboundedReceiver<String>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |_, cx| {
            let progress_home = home.clone();
            let progress_guard = cancel.clone();
            let progress_task = cx.spawn(async move |cx| {
                while let Some(msg) = progress_rx.recv().await {
                    let _ = progress_home.update(cx, |state, cx| {
                        if state.plugin_cancel.as_ref().is_some_and(|active| Arc::ptr_eq(active, &progress_guard)) {
                            state.plugin_progress = Some(msg.clone().into());
                            state.status.say(msg);
                            cx.notify();
                        }
                    });
                }
            });
            let ended = worker.await;
            progress_task.await;
            cx.update(|cx| apply_ended(&home, &cancel, ended, cx));
        })
        .detach();
    }

    /// Cancels any active background import/export job on disconnect, DB switch, or app exit.
    pub(crate) fn close_plugin(&mut self, _cx: &mut App) {
        if let Some(flag) = self.plugin_cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self.plugin_progress = None;
    }
}

async fn collect_group_dir(dir: &Path, cloud_lower: bool) -> Result<Option<GroupSource>, String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(None);
    };
    let mut db_paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("db") || ext.eq_ignore_ascii_case("sqlite")))
        .collect();
    db_paths.sort();
    if db_paths.is_empty() {
        return Ok(None);
    }

    let mut dbs = Vec::new();
    let mut total_bytes = 0u64;
    for path in db_paths {
        let size_bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        if let Ok(SqliteOrigin::Metra { compatible: true, projects, .. }) = inspect_sqlite(&path).await {
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("base");
            dbs.push(GroupDbFile {
                slug: sanitize_db_slug(stem, cloud_lower),
                path,
                projects: projects.into_iter().map(|p| p.name).collect(),
            });
            total_bytes += size_bytes;
        }
    }
    if dbs.is_empty() {
        return Ok(None);
    }
    let folder_name = dir.file_name().and_then(|s| s.to_str()).unwrap_or("grupo");
    Ok(Some(GroupSource {
        source_dir: dir.to_path_buf(),
        target_name: sanitize_db_slug(folder_name, cloud_lower),
        dbs,
        total_bytes,
    }))
}

async fn discover_groups(paths: Vec<PathBuf>, cloud_lower: bool) -> Result<(Vec<GroupSource>, Vec<String>), String> {
    let mut groups = Vec::new();
    let mut errors = Vec::new();

    for path in paths {
        if !path.is_dir() {
            errors.push(format!("{}: selecciona una carpeta de grupo o un espacio .turso.", path.display()));
            continue;
        }
        // Check if this folder itself is a group containing Metra .db files.
        if let Some(group) = collect_group_dir(&path, cloud_lower).await? {
            groups.push(group);
            continue;
        }
        // Otherwise scan subdirectories (e.g. user selected an entire `.turso` space folder).
        let mut subdirs: Vec<PathBuf> = std::fs::read_dir(&path)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        subdirs.sort();
        let before = groups.len();
        for sub in subdirs {
            if let Some(group) = collect_group_dir(&sub, cloud_lower).await? {
                groups.push(group);
            }
        }
        if groups.len() == before {
            errors.push(format!("{}: no contiene bases de datos de Metra (.db) compatibles.", path.display()));
        }
    }
    Ok((groups, errors))
}

async fn discover_databases(paths: Vec<PathBuf>, cloud_lower: bool) -> Result<(Vec<DbSource>, Vec<String>), String> {
    let mut out = Vec::new();
    let mut errors = Vec::new();

    for path in paths {
        let size_bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("base");
        let target_name = sanitize_db_slug(stem, cloud_lower);

        if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("metra") || ext.eq_ignore_ascii_case("bix")) {
            match read_metra_file(&path) {
                Ok(file) => out.push(DbSource {
                    target_name: sanitize_db_slug(&file.project.name, cloud_lower),
                    path: path.clone(),
                    size_bytes,
                    kind: DbSourceKind::ProjectFile { source: ProjectSource::MetraFile(path) },
                }),
                Err(err) => out.push(DbSource { path, target_name, size_bytes, kind: DbSourceKind::Invalid { reason: err } }),
            }
            continue;
        }
        if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("dprj")) {
            match read_dprj_file(&path) {
                Ok(file) => out.push(DbSource {
                    target_name: sanitize_db_slug(&file.project.name, cloud_lower),
                    path: path.clone(),
                    size_bytes,
                    kind: DbSourceKind::ProjectFile { source: ProjectSource::DelphinDprj(path) },
                }),
                Err(err) => out.push(DbSource { path, target_name, size_bytes, kind: DbSourceKind::Invalid { reason: err } }),
            }
            continue;
        }

        match inspect_sqlite(&path).await {
            Ok(SqliteOrigin::Metra { version, compatible: true, projects }) => {
                out.push(DbSource { path, target_name, size_bytes, kind: DbSourceKind::Metra { projects, version } });
            }
            Ok(SqliteOrigin::Metra { version, compatible: false, .. }) => {
                let ver = version.as_deref().unwrap_or("otra versión");
                let reason = format!("Pertenece a Metra {ver} y no es compatible con esta compilación.");
                errors.push(format!("{}: {reason}", path.display()));
                out.push(DbSource { path, target_name, size_bytes, kind: DbSourceKind::Invalid { reason } });
            }
            Ok(SqliteOrigin::Delphin) => {
                let path_clone = path.clone();
                let budgets_res = tokio::task::spawn_blocking(move || Delphin::open(&path_clone).and_then(|b| b.budgets()).map_err(|e| e.to_string())).await;
                match budgets_res {
                    Ok(Ok(budgets)) if !budgets.is_empty() => {
                        out.push(DbSource { path, target_name, size_bytes, kind: DbSourceKind::Delphin { budgets } });
                    }
                    Ok(Ok(_)) => {
                        let reason = "Base de Delphin sin presupuestos.".to_owned();
                        errors.push(format!("{}: {reason}", path.display()));
                        out.push(DbSource { path, target_name, size_bytes, kind: DbSourceKind::Invalid { reason } });
                    }
                    Ok(Err(err)) => {
                        errors.push(format!("{}: {err}", path.display()));
                        out.push(DbSource { path, target_name, size_bytes, kind: DbSourceKind::Invalid { reason: err } });
                    }
                    Err(err) => {
                        out.push(DbSource { path, target_name, size_bytes, kind: DbSourceKind::Invalid { reason: err.to_string() } });
                    }
                }
            }
            Ok(SqliteOrigin::UnknownSqlite { table_count }) => {
                let reason = format!("SQLite genérico ({table_count} tablas), no pertenece a Metra ni a Delphin.");
                errors.push(format!("{}: {reason}", path.display()));
                out.push(DbSource { path, target_name, size_bytes, kind: DbSourceKind::Invalid { reason } });
            }
            Ok(SqliteOrigin::NotSqlite) => {
                let reason = "No es un archivo SQLite, .metra ni .dprj válido.".to_owned();
                errors.push(format!("{}: {reason}", path.display()));
                out.push(DbSource { path, target_name, size_bytes, kind: DbSourceKind::Invalid { reason } });
            }
            Err(err) => {
                let reason = crate::comun::errores::SessionError::from(err).to_string();
                errors.push(format!("{}: {reason}", path.display()));
                out.push(DbSource { path, target_name, size_bytes, kind: DbSourceKind::Invalid { reason } });
            }
        }
    }
    Ok((out, errors))
}

async fn list_project_sources(paths: Vec<PathBuf>) -> (Vec<ListRow>, Vec<String>) {
    let (mut found, mut errors) = (Vec::new(), Vec::new());
    for path in paths {
        let file = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("metra") || ext.eq_ignore_ascii_case("bix")) {
            let name = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
            found.push(ListRow::new(
                name,
                file,
                Some("Metra (.metra)"),
                metra_ui::form::Tone::Success,
                false,
                ListRowKind::ImportProject(ProjectSource::MetraFile(path)),
            ));
            continue;
        }
        if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("dprj")) {
            match read_dprj_file(&path) {
                Ok(parsed) => {
                    let mut detail_parts = vec![file];
                    if let Some(client) = parsed.project.client {
                        detail_parts.push(client);
                    }
                    detail_parts.push(format!("{} filas", parsed.items.len()));
                    found.push(ListRow::new(
                        parsed.project.name,
                        detail_parts.join(" · "),
                        Some("Delphin (.dprj)"),
                        metra_ui::form::Tone::Accent,
                        false,
                        ListRowKind::ImportProject(ProjectSource::DelphinDprj(path)),
                    ));
                }
                Err(error) => errors.push(error),
            }
            continue;
        }
        match inspect_sqlite(&path).await {
            Ok(SqliteOrigin::Metra { compatible: true, projects, .. }) => {
                if projects.is_empty() {
                    errors.push(format!("{}: esta base de Metra no tiene proyectos.", path.display()));
                } else {
                    for proj in projects {
                        let mut parts = vec![file.clone()];
                        if let Some(client) = &proj.client {
                            parts.push(client.clone());
                        }
                        if let Some(total) = proj.budget_total {
                            parts.push(format!("S/ {}", metra_calc::numero::money(total, metra_calc::numero::MONEY)));
                        }
                        found.push(ListRow::new(
                            proj.name.clone(),
                            parts.join(" · "),
                            Some("Base Metra"),
                            metra_ui::form::Tone::Success,
                            false,
                            ListRowKind::ImportProject(ProjectSource::MetraDb(path.clone(), proj.name)),
                        ));
                    }
                }
            }
            Ok(SqliteOrigin::Metra { compatible: false, version, .. }) => {
                let ver = version.as_deref().unwrap_or("otra versión");
                errors.push(format!("{}: pertenece a Metra {ver} y no es compatible con esta compilación.", path.display()));
            }
            Ok(SqliteOrigin::Delphin) => match tokio::task::spawn_blocking({
                let path = path.clone();
                move || {
                    let f = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let budgets = Delphin::open(&path).and_then(|b| b.budgets()).map_err(|e| format!("No se pudo leer {}: {e}", path.display()))?;
                    if budgets.is_empty() {
                        return Err(format!("{}: esta base no tiene presupuestos.", path.display()));
                    }
                    Ok(budgets
                        .into_iter()
                        .map(|row| {
                            let detail = format!("{f} · {}", budget_summary(&row));
                            ListRow::new(
                                row.name.clone(),
                                detail,
                                Some("Delphin"),
                                metra_ui::form::Tone::Accent,
                                false,
                                ListRowKind::ImportProject(ProjectSource::DelphinDb(path.clone(), row)),
                            )
                        })
                        .collect::<Vec<_>>())
                }
            })
            .await
            {
                Ok(Ok(items)) => found.extend(items),
                Ok(Err(error)) => errors.push(error),
                Err(error) => errors.push(error.to_string()),
            },
            Ok(SqliteOrigin::UnknownSqlite { .. }) => {
                errors.push(format!("{}: archivo SQLite no reconocido (no es Metra ni Delphin Express).", path.display()));
            }
            Ok(SqliteOrigin::NotSqlite) => {
                errors.push(format!("{}: no es un archivo SQLite, .metra ni .dprj válido.", path.display()));
            }
            Err(error) => errors.push(format!("No se pudo inspeccionar {}: {}", path.display(), crate::comun::errores::SessionError::from(error))),
        }
    }
    (found, errors)
}

fn budget_summary(row: &BudgetRow) -> String {
    let mut parts = Vec::new();
    if let Some(client) = &row.client {
        parts.push(client.clone());
    }
    if let Some(date) = &row.date {
        parts.push(date.clone());
    }
    if let Some(total) = row.total {
        parts.push(format!("S/ {}", metra_calc::numero::money(total, metra_calc::numero::MONEY)));
    }
    if row.template {
        parts.push("plantilla".into());
    }
    parts.join(" · ")
}

fn same_project_source(a: &ProjectSource, b: &ProjectSource) -> bool {
    match (a, b) {
        (ProjectSource::MetraFile(a), ProjectSource::MetraFile(b)) => a == b,
        (ProjectSource::MetraDb(a, pa), ProjectSource::MetraDb(b, pb)) => a == b && pa == pb,
        (ProjectSource::DelphinDb(a, x), ProjectSource::DelphinDb(b, y)) => a == b && x.budget == y.budget,
        (ProjectSource::DelphinDprj(a), ProjectSource::DelphinDprj(b)) => a == b,
        _ => false,
    }
}

fn sanitize_db_slug(stem: &str, cloud_lowercase: bool) -> String {
    let mut out: String = stem
        .trim()
        .chars()
        .take(64)
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                if cloud_lowercase {
                    if c == '_' { '-' } else { c.to_ascii_lowercase() }
                } else {
                    c
                }
            } else if cloud_lowercase {
                '-'
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty() {
        out.push_str("base");
    }
    out
}

/// Reads, decodes, and validates a `.metra` file in a single pass.
fn read_metra_file(path: &Path) -> Result<ProjectFile, String> {
    let size = std::fs::metadata(path).map_err(|e| format!("No se pudo leer {}: {e}", path.display()))?.len();
    if size > METRA_MAX {
        return Err(format!("No se pudo leer {}: el archivo es demasiado grande para un proyecto", path.display()));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("No se pudo leer {}: {e}", path.display()))?;
    let file = ProjectFile::decode(&bytes).map_err(|e| format!("No se pudo leer {}: {e}", path.display()))?;
    file.check().map_err(|e| format!("No se pudo leer {}: {e}", path.display()))?;
    Ok(file)
}

/// Reads and parses a Delphin Express `.dprj` file into a [`ProjectFile`].
fn read_dprj_file(path: &Path) -> Result<ProjectFile, String> {
    let size = std::fs::metadata(path).map_err(|e| format!("No se pudo leer {}: {e}", path.display()))?.len();
    if size > METRA_MAX {
        return Err(format!("No se pudo leer {}: el archivo es demasiado grande para un proyecto", path.display()));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("No se pudo leer {}: {e}", path.display()))?;
    let mut file = dprj::read_to_metra(&bytes)?;
    if file.project.name.trim().is_empty() {
        file.project.name = path.file_stem().map_or_else(|| "Proyecto Delphin".into(), |s| s.to_string_lossy().into_owned());
    }
    Ok(file)
}

fn safe_name(name: &str) -> String {
    let clean: String = name.chars().map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() { '_' } else { c }).collect();
    let clean = clean.trim().trim_end_matches('.');
    if clean.is_empty() { "proyecto".into() } else { clean.into() }
}

fn free_path(folder: &Path, name: &str, ext: &str) -> PathBuf {
    let name: String = safe_name(name).chars().take(NAME_MAX).collect();
    let name = name.trim_end();
    let mut path = folder.join(format!("{name}.{ext}"));
    let mut n = 2;
    while path.exists() {
        path = folder.join(format!("{name} ({n}).{ext}"));
        n += 1;
    }
    path
}

fn exported_summary(written: usize, place: &Path, failed: &[String]) -> String {
    let base = match written {
        0 => "No se exportó ningún proyecto.".to_owned(),
        1 => format!("1 proyecto exportado en {}.", place.display()),
        n => format!("{n} proyectos exportados en {}.", place.display()),
    };
    if failed.is_empty() { base } else { format!("{base} {} con error: {}", failed.len(), failed[0]) }
}
