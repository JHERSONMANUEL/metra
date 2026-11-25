//! Metra Conversiones opened by Metra as its plugin (`metra_backup::plugin`): one small window for one
//! task. Projects go to Metra, or come from it, over the pipe; the heavy part (Delphin, SQLite,
//! files) runs here, off the UI thread. The program quits once the task is done, when its window
//! closes, or when Metra goes away (its pipe ends): nothing of it stays open.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use gpui_kit::{
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Sizable,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
    },
    prelude::FluentBuilder,
    *,
};
use metra_backup::metra_files::ProjectFile;
use metra_backup::plugin::{self, Tag, Task};

use super::{documents, from_metra::read_metra_bytes, safe_name, texts};
use crate::delphin::{
    from_metra,
    read::{BudgetRow, Delphin},
    to_metra,
};

/// Where a project to bring in is.
enum Source {
    Metra(PathBuf),
    Delphin(PathBuf, BudgetRow),
}

/// A row of the list: a project to bring in (with its `source`) or one of Metra to take out.
struct Item {
    name: String,
    detail: String,
    source: Option<Source>,
    checked: bool,
}

/// What the projects taken out become.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Delphin,
    Metra,
}

pub struct PluginView {
    task: Task,
    items: Vec<Item>,
    format: Format,
    busy: bool,
    error: Option<SharedString>,
}

impl PluginView {
    pub(super) fn new(task: Task, cx: &mut Context<Self>) -> Self {
        let mut view = Self { task, items: Vec::new(), format: Format::Delphin, busy: false, error: None };
        if task == Task::Export {
            view.busy = true;
            view.wait_names(cx);
        }
        view
    }

    /// Export: the projects Metra offers, first thing on the pipe. No Metra, no task.
    fn wait_names(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let names = cx
                .background_spawn(async {
                    loop {
                        match plugin::read(&mut io::stdin()) {
                            Ok(Some((Tag::Names, payload))) => return Some(plugin::parse_names(&payload)),
                            Ok(Some(_)) => {}
                            Ok(None) | Err(_) => return None,
                        }
                    }
                })
                .await;
            let _ = this.update(cx, |view, cx| match names {
                Some(names) => {
                    view.items = names.into_iter().map(|name| Item { name, detail: String::new(), source: None, checked: true }).collect();
                    view.busy = false;
                    cx.notify();
                }
                None => cx.quit(),
            });
        })
        .detach();
    }

    /// Import: Delphin bases and `.metra` files, several at once; each base lists its presupuestos.
    fn choose_files(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some(texts::PICK_SOURCES.into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else { return };
            let _ = this.update(cx, |view, cx| {
                view.busy = true;
                view.error = None;
                cx.notify();
            });
            let (found, errors) = cx.background_spawn(async move { list_sources(paths) }).await;
            let _ = this.update(cx, |view, cx| {
                // A file chosen twice is listed once.
                let known = |item: &Item| view.items.iter().any(|old| same_source(old.source.as_ref(), item.source.as_ref()));
                let fresh: Vec<Item> = found.into_iter().filter(|item| !known(item)).collect();
                view.items.extend(fresh);
                view.error = (!errors.is_empty()).then(|| errors.join("\n").into());
                view.busy = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle(&mut self, at: usize, checked: bool, cx: &mut Context<Self>) {
        if let Some(item) = self.items.get_mut(at) {
            item.checked = checked;
            cx.notify();
        }
    }

    fn toggle_all(&mut self, cx: &mut Context<Self>) {
        let all = self.items.iter().all(|item| item.checked);
        self.items.iter_mut().for_each(|item| item.checked = !all);
        cx.notify();
    }

    /// Import: converts the chosen ones one by one and sends each to Metra as it is ready (only
    /// one project in memory at a time), then quits.
    fn import(&mut self, cx: &mut Context<Self>) {
        let sources: Vec<Source> = self.items.iter_mut().filter(|item| item.checked).filter_map(|item| item.source.take()).collect();
        if self.busy || sources.is_empty() {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        cx.spawn(async move |_, cx| {
            cx.background_spawn(async move { send_projects(sources) }).await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    }

    /// Export: asks where (Delphin: one base for all, `exportdbmetra.sqlite`; `.metra`: a folder,
    /// one file each), tells Metra the chosen ones, writes each as it comes, then quits.
    fn export(&mut self, cx: &mut Context<Self>) {
        let wanted: Vec<String> = self.items.iter().filter(|item| item.checked).map(|item| item.name.clone()).collect();
        if self.busy || wanted.is_empty() {
            return;
        }
        let format = self.format;
        let receiver = match format {
            Format::Delphin => {
                let chosen = cx.prompt_for_new_path(&documents(), Some(texts::EXPORT_BASE));
                cx.spawn(async move |_, _| chosen.await.ok().and_then(Result::ok).flatten())
            }
            Format::Metra => {
                let chosen = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(texts::PICK_FOLDER.into()) });
                cx.spawn(async move |_, _| chosen.await.ok().and_then(Result::ok).flatten().and_then(|paths| paths.into_iter().next()))
            }
        };
        cx.spawn(async move |this, cx| {
            let Some(mut place) = receiver.await else { return };
            if format == Format::Delphin && place.extension().is_none() {
                place.set_extension("sqlite");
            }
            let _ = this.update(cx, |view, cx| {
                view.busy = true;
                view.error = None;
                cx.notify();
            });
            let target = match format {
                Format::Delphin => Target::Delphin(place),
                Format::Metra => Target::Metra(place),
            };
            cx.background_spawn(async move { receive_projects(&wanted, &target) }).await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    }
}

/// Where the projects taken out go.
enum Target {
    /// One Delphin base holding them all.
    Delphin(PathBuf),
    /// A folder, one `.metra` each.
    Metra(PathBuf),
}

/// The projects in `paths`: a `.metra` (or a `.bix`, its name before Metra) is one; a Delphin
/// base, each of its presupuestos. What could not be read is said, the rest listed.
fn list_sources(paths: Vec<PathBuf>) -> (Vec<Item>, Vec<String>) {
    let (mut found, mut errors) = (Vec::new(), Vec::new());
    for path in paths {
        let file = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("metra") || ext.eq_ignore_ascii_case("bix")) {
            let name = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
            found.push(Item { name, detail: file, source: Some(Source::Metra(path)), checked: true });
            continue;
        }
        match Delphin::open(&path).and_then(|base| base.budgets()) {
            Ok(budgets) if budgets.is_empty() => errors.push(texts::not_read(&path, &texts::NO_BUDGETS)),
            Ok(budgets) => found.extend(budgets.into_iter().map(|row| Item {
                name: row.name.clone(),
                detail: format!("{file} · {}", texts::budget_summary(&row)),
                source: Some(Source::Delphin(path.clone(), row)),
                checked: true,
            })),
            Err(error) => errors.push(texts::not_read(&path, &error)),
        }
    }
    (found, errors)
}

fn same_source(a: Option<&Source>, b: Option<&Source>) -> bool {
    match (a, b) {
        (Some(Source::Metra(a)), Some(Source::Metra(b))) => a == b,
        (Some(Source::Delphin(a, x)), Some(Source::Delphin(b, y))) => a == b && x.budget == y.budget,
        _ => false,
    }
}

/// Converts and sends each source as a `Project` frame, then `Done` with what happened. A base
/// is opened once for all its presupuestos chosen.
fn send_projects(sources: Vec<Source>) {
    let mut out = io::stdout().lock();
    let (mut sent, mut failed) = (0usize, Vec::new());
    // The base open now, or why it did not open: each one once for all its presupuestos.
    let mut opened: Option<(PathBuf, Result<Delphin, String>)> = None;
    for source in sources {
        let bytes = match &source {
            Source::Metra(path) => read_metra_bytes(path).map(|(bytes, _)| bytes),
            Source::Delphin(path, row) => {
                if opened.as_ref().is_none_or(|(open, _)| open != path) {
                    opened = Some((path.clone(), Delphin::open(path).map_err(|e| texts::not_read(path, &e))));
                }
                match opened.as_ref().map(|(_, base)| base) {
                    Some(Ok(base)) => base.read(row).map_err(|e| texts::not_read(path, &e)).and_then(|read| to_metra::convert(&read).0.encode().map_err(|e| texts::file_error(path, &e))),
                    Some(Err(error)) => Err(error.clone()),
                    None => Err(texts::not_read(path, &texts::NOT_A_BASE)),
                }
            }
        };
        match bytes {
            Ok(bytes) => {
                if plugin::write(&mut out, Tag::Project, &bytes).is_err() {
                    // Metra is gone: nobody to send the rest to.
                    return;
                }
                sent += 1;
            }
            Err(error) => failed.push(error),
        }
    }
    let _ = plugin::write(&mut out, Tag::Done, texts::sent(sent, &failed).as_bytes());
    let _ = out.flush();
}

/// Tells Metra the `wanted` projects and writes each one Metra sends, in order, as it comes (one in
/// memory at a time). The Delphin base is put in place once all came; if Metra goes away first,
/// nothing is left half written.
fn receive_projects(wanted: &[String], target: &Target) {
    let mut out = io::stdout().lock();
    if plugin::write(&mut out, Tag::Wanted, &plugin::names(wanted)).is_err() {
        return;
    }
    let mut input = io::stdin().lock();
    let (mut written, mut failed) = (0usize, Vec::new());
    let mut names = wanted.iter();
    // Made with the first project: no project, no file.
    let mut base: Option<from_metra::Export> = None;
    loop {
        match plugin::read(&mut input) {
            Ok(Some((Tag::Project, bytes))) => {
                let name = names.next().map_or(texts::UNNAMED, String::as_str);
                let done = match target {
                    Target::Metra(folder) => {
                        let path = free_path(folder, name, "metra");
                        metra_ui::files::write_whole(&path, &bytes).map_err(|e| texts::file_error(&path, &e))
                    }
                    Target::Delphin(path) => add_to_base(&mut base, path, &bytes, name),
                };
                match done {
                    Ok(()) => written += 1,
                    Err(error) => failed.push(error),
                }
            }
            Ok(Some((Tag::Done, _))) => break,
            Ok(Some(_)) => {}
            // Metra is gone before the end: nobody to tell (an unfinished base removes itself).
            Ok(None) | Err(_) => return,
        }
    }
    let place = match target {
        Target::Delphin(path) => {
            if let Some(export) = base.take()
                && let Err(error) = export.finish()
            {
                failed.push(texts::file_error(path, &error));
                written = 0;
            }
            path.as_path()
        }
        Target::Metra(folder) => folder.as_path(),
    };
    let _ = plugin::write(&mut out, Tag::Done, texts::exported(written, place, &failed).as_bytes());
}

/// One project more into the Delphin base at `path`, made with the first one.
fn add_to_base(base: &mut Option<from_metra::Export>, path: &Path, bytes: &[u8], name: &str) -> Result<(), String> {
    let file = ProjectFile::decode(bytes).map_err(|e| format!("{name}: {e}"))?;
    if base.is_none() {
        *base = Some(from_metra::Export::create(from_metra::EMPTY_BASE, path).map_err(|e| texts::file_error(path, &e))?);
    }
    let export = base.as_mut().expect("just made");
    export.add(&file).map_err(|e| format!("{name}: {e}"))
}

/// The longest file name a project gives, without its extension.
const NAME_MAX: usize = 60;

/// `folder/name.ext`, or `name (2).ext`… when taken.
fn free_path(folder: &Path, name: &str, ext: &str) -> PathBuf {
    // Project names can be whole sentences: the file keeps their start.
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

impl Render for PluginView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (page, card, line, quiet, danger) = (theme.muted, theme.background, theme.border, theme.muted_foreground, theme.danger);
        let import = self.task == Task::Import;
        let (title, hint) = if import { (texts::PLUGIN_IMPORT, texts::PLUGIN_IMPORT_HINT) } else { (texts::PLUGIN_EXPORT, texts::PLUGIN_EXPORT_HINT) };
        let chosen = self.items.iter().filter(|item| item.checked).count();
        let mut list = div().id("items").flex_1().min_h_0().flex().flex_col().overflow_y_scroll();
        if self.items.is_empty() {
            let empty = if import {
                texts::PLUGIN_NOTHING
            } else if self.busy {
                texts::WORKING
            } else {
                texts::PLUGIN_NO_PROJECTS
            };
            list = list.child(div().p_6().text_color(quiet).child(empty));
        }
        for (at, item) in self.items.iter().enumerate() {
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(line)
                    .child(Checkbox::new(("item", at)).checked(item.checked).disabled(self.busy).on_click(cx.listener(move |view, checked: &bool, _, cx| view.toggle(at, *checked, cx))))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(div().font_semibold().truncate().child(item.name.clone()))
                            .when(!item.detail.is_empty(), |text| text.child(div().text_xs().text_color(quiet).truncate().child(item.detail.clone()))),
                    ),
            );
        }
        let tools = div()
            .flex()
            .items_center()
            .gap_2()
            .when(import, |row| row.child(Button::new("choose").outline().label(texts::CHOOSE_SOURCES).disabled(self.busy).on_click(cx.listener(|view, _, _, cx| view.choose_files(cx)))))
            .when(!import, |row| {
                row.child(
                    Button::new("to-delphin")
                        .small()
                        .label(texts::AS_DELPHIN)
                        .when(self.format == Format::Delphin, |b| b.primary())
                        .when(self.format != Format::Delphin, |b| b.outline())
                        .disabled(self.busy)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.format = Format::Delphin;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("to-metra")
                        .small()
                        .label(texts::AS_METRA)
                        .when(self.format == Format::Metra, |b| b.primary())
                        .when(self.format != Format::Metra, |b| b.outline())
                        .disabled(self.busy)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.format = Format::Metra;
                            cx.notify();
                        })),
                )
            })
            .child(div().flex_1())
            .when(!self.items.is_empty(), |row| row.child(Button::new("all").ghost().small().label(texts::ALL).disabled(self.busy).on_click(cx.listener(|view, _, _, cx| view.toggle_all(cx)))));
        let go = Button::new("go")
            .primary()
            .label(texts::plugin_go(import, chosen))
            .disabled(self.busy || chosen == 0)
            .on_click(cx.listener(move |view, _, _, cx| if import { view.import(cx) } else { view.export(cx) }));
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_4()
            .p_6()
            .bg(page)
            .text_color(theme.foreground)
            .text_sm()
            .child(div().flex().flex_col().gap_1().child(div().text_xl().font_bold().child(title)).child(div().text_color(quiet).child(hint)))
            .child(tools)
            .child(div().flex_1().min_h_0().flex().flex_col().bg(card).border_1().border_color(line).rounded_xl().overflow_hidden().child(list))
            .when_some(self.error.clone(), |page, error| page.child(div().p_3().rounded_lg().border_1().border_color(danger.opacity(0.5)).text_color(danger).child(error)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(self.busy, |row| row.child(div().text_color(quiet).child(texts::WORKING)))
                    .child(div().flex_1())
                    .child(Button::new("cancel").ghost().label(texts::CANCEL).on_click(|_, _, cx| cx.quit()))
                    .child(go),
            )
    }
}
