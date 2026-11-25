//! The window: the converters on the left, the chosen one on the right as numbered steps, each
//! shown once the one before is done. Files are read, converted and written off the UI thread.

mod from_bix;
mod plugin;
mod texts;
mod to_bix;

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use gpui_kit::{
    assets::{Assets, IconName},
    base::StyledExt,
    component::{ActiveTheme, Icon, Sizable, Theme, ThemeMode, button::Button},
    prelude::FluentBuilder,
    *,
};

// GPUI Kit's `Assets` embeds only its components' icons: the menu's others go here, by name.
gpui_kit::assets::icon_assets!(MenuIcons, [Database, FileText, Layers]);

/// The menu's icons, then GPUI Kit's.
struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match MenuIcons.load(path)? {
            Some(bytes) => Ok(Some(bytes)),
            None => Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = Assets.list(path)?;
        paths.extend(MenuIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

/// Opens the window and runs until it closes: the converters, or as BIX's plugin, the one for
/// `task`.
pub fn run(task: Option<bix_backup::plugin::Task>) {
    application().with_assets(AppAssets).run(move |cx| {
        init(cx);
        Theme::change(ThemeMode::Light, None, cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let title = format!("{} {}", texts::TITLE, env!("CARGO_PKG_VERSION"));
        let (window, least) = if task.is_some() { (size(px(640.), px(560.)), size(px(520.), px(420.))) } else { (size(px(900.), px(640.)), size(px(680.), px(480.))) };
        let options = WindowOptions {
            titlebar: Some(TitlebarOptions { title: Some(title.into()), ..Default::default() }),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, window, cx))),
            window_min_size: Some(least),
            ..Default::default()
        };
        let opened = match task {
            Some(task) => open_window(options, cx, move |_, cx| cx.new(|cx| plugin::PluginView::new(task, cx))).map(drop),
            None => open_window(options, cx, |_, cx| cx.new(|_| Conversiones::new())).map(drop),
        };
        if let Err(error) = opened {
            eprintln!("{}: {error}", texts::NOT_OPENED);
            // As a plugin, BIX waits for it: no window, nothing to wait for.
            cx.quit();
        }
    });
}

/// The converters of the menu.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    DelphinToBix,
    BixToDelphin,
}

/// What a conversion left: the file written, what it holds and what to look at.
pub(crate) struct Outcome {
    path: PathBuf,
    summary: String,
    notes: Vec<String>,
}

pub struct Conversiones {
    tool: Tool,
    to_bix: to_bix::State,
    from_bix: from_bix::State,
    busy: bool,
    error: Option<SharedString>,
}

impl Conversiones {
    fn new() -> Self {
        Self { tool: Tool::DelphinToBix, to_bix: Default::default(), from_bix: Default::default(), busy: false, error: None }
    }

    /// Work starts: the last error goes away.
    fn begin(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        self.error = None;
        cx.notify();
    }

    fn fail(&mut self, error: String, cx: &mut Context<Self>) {
        self.busy = false;
        self.error = Some(error.into());
        cx.notify();
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        self.busy = false;
        cx.notify();
    }

    fn choose(&mut self, tool: Tool, cx: &mut Context<Self>) {
        if !self.busy {
            self.tool = tool;
            self.error = None;
            cx.notify();
        }
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let (quiet, band, line, brand, brand_text) = (theme.muted_foreground, theme.sidebar, theme.sidebar_border, theme.primary, theme.primary_foreground);
        let badge = div().size(px(34.)).flex_none().flex().items_center().justify_center().rounded_lg().bg(brand).text_color(brand_text).font_bold().child("B");
        let title = div().flex().flex_col().child(div().font_semibold().child(texts::TITLE)).child(div().text_xs().text_color(quiet).child(format!("Versión {}", env!("CARGO_PKG_VERSION"))));
        div()
            .w(px(232.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap_1()
            .p_3()
            .bg(band)
            .text_color(theme.sidebar_foreground)
            .border_r_1()
            .border_color(line)
            .child(div().flex().items_center().gap_3().px_2().pt_1().pb_4().mb_2().border_b_1().border_color(line).child(badge).child(title))
            .child(div().px_2().pb_1().text_xs().font_semibold().text_color(quiet).child(texts::MENU.to_uppercase()))
            .child(self.entry("delphin-to-bix", IconName::Database, texts::DELPHIN_TO_BIX, Some(Tool::DelphinToBix), cx))
            .child(self.entry("bix-to-delphin", IconName::FileText, texts::BIX_TO_DELPHIN, Some(Tool::BixToDelphin), cx))
            .child(self.entry("s10-to-bix", IconName::Layers, texts::S10_TO_BIX, None, cx))
    }

    /// A converter of the menu; one without `tool` is coming and cannot be chosen yet.
    fn entry(&self, id: &'static str, icon: IconName, label: &'static str, tool: Option<Tool>, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme();
        let (accent, accent_text, quiet, brand, line) = (theme.sidebar_accent, theme.sidebar_accent_foreground, theme.muted_foreground, theme.primary, theme.sidebar_border);
        let chosen = tool == Some(self.tool);
        let row = div()
            .id(id)
            .flex()
            .items_center()
            .gap_2p5()
            .px_2p5()
            .py_2()
            .rounded_md()
            .border_l_2()
            .border_color(transparent_black())
            .child(Icon::new(icon).small().when(chosen, |i| i.text_color(brand)))
            .child(div().flex_1().child(label));
        match tool {
            None => row.text_color(quiet).child(div().px_1p5().rounded_full().border_1().border_color(line).text_xs().child(texts::SOON)),
            Some(tool) => row
                .when(chosen, |row| row.bg(accent).text_color(accent_text).font_semibold().border_color(brand))
                .when(!chosen, |row| row.hover(move |row| row.bg(accent)))
                .when(!self.busy, |row| row.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.choose(tool, cx)))),
        }
    }
}

/// The panel's heading and what the converter does.
fn heading(title: &'static str, hint: &'static str, cx: &App) -> Div {
    div().flex().flex_col().gap_1().pb_1().child(div().text_2xl().font_bold().child(title)).child(div().text_color(cx.theme().muted_foreground).child(hint))
}

/// A step's card: its number in a circle (filled once `done`) and its heading.
fn step(number: u8, title: &'static str, done: bool, cx: &App) -> Div {
    let theme = cx.theme();
    let (brand, brand_text, line, quiet) = (theme.primary, theme.primary_foreground, theme.border, theme.muted_foreground);
    let mark = div()
        .size(px(24.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .text_xs()
        .font_semibold()
        .when(done, |m| m.bg(brand).text_color(brand_text).child(Icon::new(IconName::Check).xsmall()))
        .when(!done, |m| m.border_1().border_color(brand).text_color(brand).child(number.to_string()));
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .bg(theme.background)
        .border_1()
        .border_color(line)
        .rounded_xl()
        .shadow_sm()
        .child(div().flex().items_center().gap_2p5().child(mark).child(div().font_semibold().child(title)).when(done, |h| h.text_color(quiet)))
}

/// A chosen file: its name, and its folder below in grey.
fn file_label(path: Option<&Path>, cx: &App) -> Div {
    let quiet = cx.theme().muted_foreground;
    match path {
        None => div().text_color(quiet).child(texts::NOTHING_CHOSEN),
        Some(path) => div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(div().font_semibold().truncate().child(path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()))
            .child(div().text_xs().text_color(quiet).truncate().child(path.parent().map(|p| p.display().to_string()).unwrap_or_default())),
    }
}

/// What a conversion left: the file, what it holds, a button to see it, and what to look at.
fn outcome(id: &'static str, outcome: &Outcome, cx: &mut Context<Conversiones>) -> Div {
    let theme = cx.theme();
    let (quiet, good) = (theme.muted_foreground, theme.success);
    let path = outcome.path.clone();
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded_lg()
        .border_1()
        .border_color(good.opacity(0.4))
        .bg(good.opacity(0.06))
        .child(div().flex().flex_wrap().items_center().gap_2().child(div().font_semibold().text_color(good).child(texts::DONE)).child(outcome.path.display().to_string()))
        .child(div().text_color(quiet).child(outcome.summary.clone()))
        .child(div().flex().child(Button::new(id).outline().label(texts::SHOW_FOLDER).on_click(move |_, _, cx| cx.reveal_path(&path))))
        .when(!outcome.notes.is_empty(), |list| {
            list.child(div().pt_1().font_semibold().child(texts::NOTES)).child(
                div()
                    .id(SharedString::from(format!("{id}-notes")))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .max_h(px(220.))
                    .overflow_y_scroll()
                    .text_xs()
                    .text_color(quiet)
                    .children(outcome.notes.iter().map(|note| div().child(note.clone()))),
            )
        })
}

/// A name as a file name: the characters Windows refuses become `_`.
fn safe_name(name: &str) -> String {
    let cleaned: String = name.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c }).take(120).collect();
    let cleaned = cleaned.trim().trim_end_matches('.').to_owned();
    if cleaned.is_empty() { texts::UNNAMED.to_owned() } else { cleaned }
}

/// The user's Documents folder (else the home folder, else the temporary one).
fn documents() -> PathBuf {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
    home.as_ref().map(|h| h.join("Documents")).filter(|d| d.is_dir()).or(home).unwrap_or_else(std::env::temp_dir)
}

impl Render for Conversiones {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        // The cards are the background colour, on a muted page: each step stands out.
        let (page, foreground, quiet, danger, card, line) = (theme.muted, theme.foreground, theme.muted_foreground, theme.danger, theme.background, theme.border);
        let sidebar = self.sidebar(cx);
        let panel = match self.tool {
            Tool::DelphinToBix => self.to_bix_panel(cx),
            Tool::BixToDelphin => self.delphin_panel(cx),
        };
        div().size_full().flex().bg(page).text_color(foreground).text_sm().child(sidebar).child(
            div().id("panel").flex_1().min_w_0().h_full().flex().flex_col().gap_4().px_8().py_6().overflow_y_scroll().child(
                div()
                    .w_full()
                    .max_w(px(820.))
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(panel)
                    .when(self.busy, |panel| panel.child(div().flex().child(div().px_3().py_1().rounded_full().bg(card).border_1().border_color(line).text_color(quiet).child(texts::WORKING))))
                    .when_some(self.error.clone(), |panel, error| {
                        panel.child(div().p_3().rounded_lg().border_1().border_color(danger.opacity(0.5)).bg(danger.opacity(0.06)).text_color(danger).child(error))
                    }),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn names_become_file_names() {
        assert_eq!(super::safe_name("Obra: \"A/B\"."), "Obra_ _A_B_");
        assert_eq!(super::safe_name("  "), "proyecto");
    }

    /// An icon not embedded draws as an empty square.
    #[test]
    fn the_icons_shown_are_embedded() {
        use gpui_kit::{AssetSource, assets::IconName};
        for icon in [IconName::Database, IconName::FileText, IconName::Layers, IconName::Check] {
            assert!(super::AppAssets.load(icon.path().as_ref()).unwrap().is_some(), "{icon:?}");
        }
    }
}
