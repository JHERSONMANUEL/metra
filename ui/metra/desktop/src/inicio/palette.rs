//! Búsqueda rápida (Ctrl+K, or «Buscar…» in the top bar): one box that goes anywhere. Typing
//! narrows the pages, the projects of the list and a few actions (case and accents aside);
//! ↑ ↓ choose, Enter opens, Esc or a click outside closes.
//!
//! The box is its own view: typing and choosing redraw it alone, not the window under it. It
//! tells `Home` what to do through `Chosen`.

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Icon, Sizable, ThemeMode,
        input::{Input, InputEvent, InputState},
    },
    prelude::FluentBuilder,
    *,
};
use metra_presupuesto::search::fold;
use rust_i18n::t;

use super::{Home, Jump, Page};

/// The open box: what is typed, every entry there was when it opened (with its label folded
/// once), the ones that hold what is typed and the one chosen.
pub(crate) struct Palette {
    pub(super) query: Entity<InputState>,
    entries: Vec<(Entry, String)>,
    matches: Vec<usize>,
    selected: usize,
    /// The list's scroll: the arrows keep the chosen entry in sight.
    scroll: ScrollHandle,
    _changes: Subscription,
}

/// What the box asks of `Home`: close, or close and do this.
pub(crate) enum Chosen {
    Close,
    Run(Target),
}

impl EventEmitter<Chosen> for Palette {}

/// What an entry does.
#[derive(Clone)]
pub(crate) enum Target {
    Go(Jump),
    NewProject,
    Reconnect,
    Theme(ThemeMode),
}

/// The kind of an entry, shown at its right.
#[derive(Clone, Copy)]
enum Kind {
    Page,
    Project,
    Action,
}

struct Entry {
    icon: IconName,
    label: String,
    kind: Kind,
    target: Target,
}

/// At most this many entries show: the box narrows as one types.
const SHOWN: usize = 30;

impl Palette {
    fn new(entries: Vec<Entry>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(t!("palette.placeholder")));
        query.update(cx, |state, cx| state.focus(window, cx));
        let changes = cx.subscribe(&query, |this, query, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let typed = query.read(cx).value();
                this.narrow(&typed);
                cx.notify();
            }
        });
        let entries = entries.into_iter().map(|entry| {
            let folded = fold(&entry.label);
            (entry, folded)
        });
        let mut palette = Self { query, entries: entries.collect(), matches: Vec::new(), selected: 0, scroll: ScrollHandle::new(), _changes: changes };
        palette.narrow("");
        palette
    }

    /// The entries that hold every word typed, at most `SHOWN`.
    fn narrow(&mut self, typed: &str) {
        let typed = fold(typed);
        let words: Vec<&str> = typed.split(' ').filter(|word| !word.is_empty()).collect();
        self.matches = (0..self.entries.len()).filter(|&at| words.iter().all(|word| self.entries[at].1.contains(word))).take(SHOWN).collect();
        self.selected = 0;
    }

    /// What the chosen entry does, if any shows.
    fn chosen(&self) -> Option<Target> {
        self.matches.get(self.selected).map(|&at| self.entries[at].0.target.clone())
    }

    /// The box's own keys, before its field sees them.
    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => cx.emit(Chosen::Close),
            "up" => self.selected = self.selected.saturating_sub(1),
            "down" => self.selected = (self.selected + 1).min(self.matches.len().saturating_sub(1)),
            "enter" => {
                if let Some(target) = self.chosen() {
                    cx.emit(Chosen::Run(target));
                }
            }
            _ => return,
        }
        self.scroll.scroll_to_item(self.selected);
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for Palette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, accent, accent_text, band) = (theme.muted_foreground, theme.accent, theme.accent_foreground, theme.muted);
        let mut list = div().id("palette-list").flex().flex_col().gap_0p5().p_2().max_h(px(380.)).overflow_y_scroll().track_scroll(&self.scroll);
        if self.matches.is_empty() {
            list = list.child(div().px_3().py_6().text_sm().text_color(muted).child(t!("palette.empty")));
        }
        for (at, entry) in self.matches.iter().map(|&at| &self.entries[at].0).enumerate() {
            let kind = match entry.kind {
                Kind::Page => t!("palette.page"),
                Kind::Project => t!("palette.project"),
                Kind::Action => t!("palette.action"),
            };
            let target = entry.target.clone();
            list = list.child(
                div()
                    .id(("palette-entry", at))
                    .flex()
                    .items_center()
                    .gap_3()
                    .h_9()
                    .px_3()
                    .rounded_md()
                    .text_sm()
                    .cursor_pointer()
                    .when(at == self.selected, |row| row.bg(accent).text_color(accent_text))
                    .when(at != self.selected, |row| row.hover(move |row| row.bg(band)))
                    .child(Icon::new(entry.icon).size_4().flex_none())
                    .child(div().flex_1().min_w_0().truncate().child(entry.label.clone()))
                    .child(div().flex_none().text_xs().text_color(muted).child(kind.to_string()))
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Chosen::Run(target.clone())))),
            );
        }
        let card = div()
            .w(px(580.))
            .flex()
            .flex_col()
            .bg(theme.background)
            .border_1()
            .border_color(theme.border)
            .rounded_xl()
            .shadow_lg()
            .overflow_hidden()
            // A click inside stays inside.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .capture_key_down(cx.listener(Self::key))
            .child(div().p_3().border_b_1().border_color(theme.border).child(Input::new(&self.query).prefix(Icon::new(IconName::Search).small()).cleanable(true)))
            .child(list)
            .child(div().px_4().py_2().border_t_1().border_color(theme.border).text_xs().text_color(muted).child(t!("palette.keys")));
        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(96.))
            .bg(gpui_kit::black().opacity(0.35))
            .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.emit(Chosen::Close)))
            .child(card)
    }
}

impl Home {
    /// Opens the box, or closes it when it is open.
    pub(crate) fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            self.close_palette(window, cx);
            return;
        }
        let entries = self.palette_entries(cx);
        let palette = cx.new(|cx| Palette::new(entries, window, cx));
        let chosen = cx.subscribe_in(&palette, window, |this, _, chosen: &Chosen, window, cx| match chosen {
            Chosen::Close => this.close_palette(window, cx),
            Chosen::Run(target) => this.run(target.clone(), window, cx),
        });
        self.palette = Some((palette, chosen));
        cx.notify();
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Ctrl+K anywhere in the window.
    pub(crate) fn app_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        let ctrl = (keys.modifiers.control || keys.modifiers.platform) && !keys.modifiers.alt;
        if ctrl && keys.key == "k" {
            self.toggle_palette(window, cx);
            cx.stop_propagation();
        } else if ctrl && keys.key == "w" && let Some(active) = self.active_tab {
            self.close_tab(active, cx);
            cx.stop_propagation();
        } else if ctrl && keys.key == "tab" && !self.tabs.is_empty() {
            let next = match (self.active_tab, keys.modifiers.shift) {
                (None, false) => 0,
                (None, true) => self.tabs.len() - 1,
                (Some(i), false) => (i + 1) % self.tabs.len(),
                (Some(0), true) => self.tabs.len() - 1,
                (Some(i), true) => i - 1,
            };
            self.activate_tab(next, cx);
            cx.stop_propagation();
        }
    }

    /// Every entry there is now, in order: pages, projects, actions.
    fn palette_entries(&self, cx: &App) -> Vec<Entry> {
        let session = self.session.as_ref();
        let works = session.filter(|s| s.has_metra_tables());
        let page = |icon, label: String, page| Entry { icon, label, kind: Kind::Page, target: Target::Go(Jump::Page(page)) };
        let mut entries = vec![page(IconName::House, t!("nav.welcome").to_string(), Page::Welcome), page(IconName::FolderClosed, t!("nav.projects").to_string(), Page::Overview)];
        if let Some(project) = self.current_project() {
            entries.push(page(IconName::Building2, project.name.clone(), Page::ProjectHome));
            entries.push(page(IconName::Calculator, format!("{} · {}", t!("nav.budget"), project.name), Page::Budget));
            entries.push(page(IconName::ChartGantt, format!("{} · {}", t!("project_browser.schedule"), project.name), Page::Schedule));
        }
        if works.is_some() {
            entries.push(page(IconName::BookOpen, t!("catalogs.title").to_string(), Page::Catalogs));
        }
        let server = t!("nav.server");
        entries.extend(self.connection_tabs_list().into_iter().map(|(to, label, icon)| page(icon, format!("{server} · {label}"), to)));
        entries.push(page(IconName::Settings, t!("nav.settings").to_string(), Page::Settings));
        if let Some(session) = works {
            entries.extend(session.projects.iter().map(|project| Entry {
                icon: IconName::FolderOpen,
                label: project.name.clone(),
                kind: Kind::Project,
                target: Target::Go(Jump::Project(project.name.clone())),
            }));
        }
        let action = |icon, label: String, target| Entry { icon, label, kind: Kind::Action, target };
        if works.is_some_and(|s| s.may_manage_projects()) {
            entries.push(action(IconName::Plus, t!("palette.new_project").to_string(), Target::NewProject));
        }
        if session.is_none()
            && let Some(place) = self.saved_place()
        {
            entries.push(action(IconName::ArrowRight, t!("palette.reconnect", place = place).to_string(), Target::Reconnect));
        }
        let (mode, icon, label) = crate::comun::theme_switch(cx);
        entries.push(action(icon, label, Target::Theme(mode)));
        entries
    }

    /// Runs the entry chosen in the open box, with what it holds now: the tests set the field
    /// without typing, which tells the box nothing.
    #[cfg(test)]
    pub(crate) fn run_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((palette, _)) = &self.palette else {
            return;
        };
        let target = palette.update(cx, |palette, cx| {
            let typed = palette.query.read(cx).value();
            palette.narrow(&typed);
            palette.chosen()
        });
        if let Some(target) = target {
            self.run(target, window, cx);
        }
    }

    fn run(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        self.close_palette(window, cx);
        match target {
            Target::Go(jump) => self.jump(jump, window, cx),
            Target::NewProject => self.new_project(window, cx),
            Target::Reconnect => self.connect_saved(cx),
            Target::Theme(mode) => crate::comun::estilo::theme::apply(mode, cx),
        }
    }
}
