//! Canonical icons and semantic module colors shared across the entire Metra UI.
//!
//! Every screen (`Inicio`, `Menú del proyecto`, `Proyectos`, `Presupuesto`, `Cronograma`) pulls
//! its module badges and recurring action icons from here so identical actions always share the
//! exact same icon and color language.

use gpui_kit::{assets::IconName, component::{ActiveTheme, Icon}, *};

/// Visual identity of a top-level Metra module: its canonical icon and signature accent color.
#[derive(Clone, Copy)]
pub struct ModuleVisual {
    pub icon: IconName,
    pub color: u32,
}

pub const METRADOS: ModuleVisual = ModuleVisual { icon: IconName::Layers, color: 0x2563EB };
pub const PRESUPUESTO: ModuleVisual = ModuleVisual { icon: IconName::Calculator, color: 0x4F46E5 };
pub const CRONOGRAMA: ModuleVisual = ModuleVisual { icon: IconName::ChartGantt, color: 0x7C3AED };
pub const FORMULA: ModuleVisual = ModuleVisual { icon: IconName::ChartLine, color: 0x0D9488 };
pub const REPORTES: ModuleVisual = ModuleVisual { icon: IconName::Printer, color: 0x334155 };
pub const UTILITARIOS: ModuleVisual = ModuleVisual { icon: IconName::Settings, color: 0xEA580C };

/// Canonical action icons used uniformly across toolbars, sidebars and menus.
pub const IMPORT: IconName = IconName::Download;
pub const EXPORT: IconName = IconName::Upload;
pub const REPORTS: IconName = IconName::Printer;
pub const PROJECT: IconName = IconName::FileText;
pub const BUDGET: IconName = IconName::Calculator;
pub const SCHEDULE: IconName = IconName::ChartGantt;
pub const CONFIGURE: IconName = IconName::Settings;
pub const VERIFY: IconName = IconName::CircleCheck;
pub const REFRESH: IconName = IconName::RefreshCw;
pub const POPOUT: IconName = IconName::ExternalLink;
pub const DOCK: IconName = IconName::Minimize2;

/// Colored rounded-square module badge (36x36) used in `Inicio`, `Menú del proyecto` and `Catálogos`.
pub fn module_badge(visual: ModuleVisual) -> Div {
    div()
        .size_9()
        .flex_none()
        .rounded_lg()
        .bg(rgb(visual.color))
        .text_color(gpui_kit::white())
        .flex()
        .items_center()
        .justify_center()
        .child(Icon::new(visual.icon).size_4())
}

/// Canonical interactive module tile card shared across `Menú del proyecto`, `Catálogos` and future hubs.
pub fn module_tile(id: impl Into<ElementId>, visual: ModuleVisual, title: impl Into<SharedString>, hint: impl Into<SharedString>, cx: &App) -> Stateful<Div> {
    module_tile_with(id, visual, title, hint, None, cx)
}

/// Like [`module_tile`], with an optional trailing action element (e.g. a popout button) before the chevron.
pub fn module_tile_with(
    id: impl Into<ElementId>,
    visual: ModuleVisual,
    title: impl Into<SharedString>,
    hint: impl Into<SharedString>,
    trailing: Option<AnyElement>,
    cx: &App,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_1()
        .min_w(px(300.))
        .max_w(px(460.))
        .items_center()
        .gap_4()
        .p_5()
        .bg(cx.theme().background)
        .border_1()
        .border_color(super::theme::edge(cx))
        .rounded_xl()
        .shadow_xs()
        .child(module_badge(visual))
        .child(crate::form::titled(title, hint, cx))
        .children(trailing)
        .child(Icon::new(IconName::ChevronRight).size_5().text_color(cx.theme().muted_foreground))
}
