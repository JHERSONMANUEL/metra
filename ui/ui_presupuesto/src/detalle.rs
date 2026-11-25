//! The detail panel of the row on screen: its heading and the tabs that share it. Each tab is
//! a module of its own that draws inside the panel and keeps its own state: `acus` (ACU),
//! `metrados` and `especificaciones`. A new tab is a variant of `Tab`, an entry in `details`
//! and its module.

use gpui_kit::{
    component::{ActiveTheme, tab::TabBar},
    *,
};
use metra_core::presupuesto::format::display_code;
use rust_i18n::t;

use super::{
    Budget,
    ia::Scope,
    widgets::{pane, text, title_label},
};

/// Detail tabs of the selected item.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tab {
    Acu,
    Measurements,
    Specs,
}

/// What the panel itself keeps: the tab on screen.
pub(super) struct DetailState {
    pub(super) tab: Tab,
}

impl Default for DetailState {
    fn default() -> Self {
        Self { tab: Tab::Acu }
    }
}

impl Budget {
    /// Builds the tabs' forms that need a window, for the row on screen.
    pub(super) fn ensure_forms(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_specs_form(window, cx);
        self.ensure_acu_forms(window, cx);
    }

    /// Another row is on screen: what the tabs had open for the last one closes.
    pub(super) fn leave_row(&mut self) {
        self.editor = None;
        self.acu.adding = false;
        self.acu.marks.clear();
        self.metrados = Default::default();
    }

    pub(super) fn details(&self, cx: &mut Context<Self>) -> Div {
        let detail = pane(cx);
        let Some(item) = self.current_item() else {
            // Nothing selected: said in the middle of the panel, where the detail will be.
            let muted = cx.theme().muted_foreground;
            return detail.child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .p_6()
                    .text_color(muted)
                    .child(gpui_kit::component::Icon::new(gpui_kit::assets::IconName::FileText).size_8())
                    .child(text(t!("budget.select_item")).text_center()),
            );
        };
        let tabs: &[(&str, Tab)] = if item.is_title() {
            &[("budget.specs", Tab::Specs)]
        } else if item.is_subitem() {
            // Measured nowhere: its quantity comes from each partida that uses it.
            &[("budget.acu", Tab::Acu), ("budget.specs", Tab::Specs)]
        } else {
            &[("budget.acu", Tab::Acu), ("budget.measurements", Tab::Measurements), ("budget.specs", Tab::Specs)]
        };
        // Titles only have specifications; their ACU is the sum of what they contain.
        let tab = if item.is_title() {
            Tab::Specs
        } else if item.is_subitem() && self.detail.tab == Tab::Measurements {
            Tab::Acu
        } else {
            self.detail.tab
        };
        // The kit's segmented tabs (keys and focus are its own); a new tab is one more entry above.
        let values: Vec<Tab> = tabs.iter().map(|(_, value)| *value).collect();
        let budget = cx.entity().downgrade();
        let bar =
            TabBar::new("detail-tabs").segmented().selected_index(values.iter().position(|value| *value == tab).unwrap_or(0)).children(tabs.iter().map(|(key, _)| t!(*key).to_string())).on_click(
                move |index, _, cx| {
                    let Some(value) = values.get(*index).copied() else { return };
                    let _ = budget.update(cx, |this, cx| {
                        if !this.status.busy && this.keep_typed(cx) {
                            this.detail.tab = value;
                            this.editor = None;
                            cx.notify();
                        }
                    });
                },
            );
        let heading = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .px_3()
            .h_11()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child(format!(
                        "{} {}",
                        if item.is_title() {
                            title_label(item)
                        } else if item.is_subitem() {
                            t!("budget.subitem_level").to_string()
                        } else {
                            t!("budget.item_level").to_string()
                        },
                        // A subpartida shows the code it is printed with.
                        if item.is_subitem() { self.snapshot.subitem_code(&item.id).to_owned() } else { display_code(&item.code) }
                    )))
                    .child(self.heading_name(item, cx)),
            )
            .child(bar)
            .child(self.assistant_button(Scope::of_tab(tab), cx));
        let detail = detail.child(heading).children(self.callers(item, cx));
        match tab {
            Tab::Acu => self.acu(item, detail, cx),
            Tab::Measurements => self.measurements(item, detail, cx),
            Tab::Specs => self.specs(item, detail, cx),
        }
    }
}
