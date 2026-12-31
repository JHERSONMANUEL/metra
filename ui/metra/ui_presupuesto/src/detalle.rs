//! The detail panel of the row on screen: its heading and the tabs that share it. Each tab is
//! a module of its own that draws inside the panel and keeps its own state: `acus` (ACU),
//! `metrados` and `especificaciones`. A new tab is a variant of `Tab`, an entry in `details`
//! and its module.

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Sizable,
        button::Button,
        menu::{DropdownMenu, PopupMenuItem},
    },
    *,
};
use metra_presupuesto::format::display_code;
use rust_i18n::t;

use super::{
    Budget,
    ia::Scope,
    widgets::{pane, title_label},
};

/// Detail tabs of the selected item.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tab {
    Acu,
    Measurements,
    Specs,
}

impl Tab {
    const fn label_key(self) -> &'static str {
        match self {
            Self::Acu => "budget.acu",
            Self::Measurements => "budget.measurements",
            Self::Specs => "budget.specs",
        }
    }

    const fn icon(self) -> IconName {
        match self {
            Self::Acu => IconName::Calculator,
            Self::Measurements => IconName::Layers,
            Self::Specs => IconName::FileText,
        }
    }
}

/// What the panel itself keeps: the tab on screen (defaults to ACU and persists across partidas).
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
    pub(super) fn leave_row(&mut self, cx: &mut Context<Self>) {
        self.flush_specs(cx);
        self.editor = None;
        self.acu.adding = false;
        self.acu.marks.clear();
        self.metrados = Default::default();
    }

    pub(super) fn details(&self, cx: &mut Context<Self>) -> Div {
        let detail = pane(cx);
        let Some(item) = self.current_item() else {
            // Nothing selected: said in the middle of the panel, where the detail will be.
            return detail.child(metra_ui::form::empty_state_hint(IconName::FileText, t!("budget.select_item"), cx));
        };
        let tabs: &'static [Tab] = if item.is_title() {
            &[Tab::Specs]
        } else if item.is_subitem() {
            // Measured nowhere: its quantity comes from each partida that uses it.
            &[Tab::Acu, Tab::Specs]
        } else {
            &[Tab::Acu, Tab::Measurements, Tab::Specs]
        };
        // Titles only have specifications; their ACU is the sum of what they contain.
        // `self.detail.tab` is preserved untouched so clicking back to a partida restores the user's choice.
        let tab = if item.is_title() {
            Tab::Specs
        } else if item.is_subitem() && self.detail.tab == Tab::Measurements {
            Tab::Acu
        } else {
            self.detail.tab
        };
        let budget = cx.entity().downgrade();
        let selector: AnyElement = if tabs.len() == 1 {
            Button::new("detail-tab-picker")
                .outline()
                .small()
                .icon(tab.icon())
                .label(t!(tab.label_key()))
                .disabled(true)
                .into_any_element()
        } else {
            Button::new("detail-tab-picker")
                .outline()
                .small()
                .icon(tab.icon())
                .label(t!(tab.label_key()))
                .disabled(self.status.busy)
                .dropdown_caret(true)
                .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, _| {
                    for &choice in tabs {
                        let budget = budget.clone();
                        menu = menu.item(
                            PopupMenuItem::new(t!(choice.label_key()))
                                .icon(choice.icon())
                                .checked(choice == tab)
                                .on_click(move |_, _, cx| {
                                    let _ = budget.update(cx, |this, cx| {
                                        if !this.status.busy && this.keep_typed(cx) {
                                            if this.detail.tab == Tab::Specs && choice != Tab::Specs {
                                                this.flush_specs(cx);
                                            }
                                            this.detail.tab = choice;
                                            this.editor = None;
                                            cx.notify();
                                        }
                                    });
                                }),
                        );
                    }
                    menu
                })
                .into_any_element()
        };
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
            .child(selector)
            .child(self.assistant_button(Scope::of_tab(tab), cx));
        let detail = detail.child(heading).children(self.callers(item, cx));
        match tab {
            Tab::Acu => self.acu(item, detail, cx),
            Tab::Measurements => self.measurements(item, detail, cx),
            Tab::Specs => self.specs(item, detail, cx),
        }
    }
}
