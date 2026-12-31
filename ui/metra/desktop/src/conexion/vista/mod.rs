//! «Conexión»: Carpeta local (embebido) y Remoto (Turso Cloud).

mod admin;
mod connections;
pub(crate) mod users;

use gpui_kit::assets::IconName;
use rust_i18n::t;

use crate::inicio::{Home, Page};

impl Home {
    /// The connection's modes for breadcrumb navigation: Carpeta local and Remoto.
    pub(crate) fn connection_tabs_list(&self) -> Vec<(Page, String, IconName)> {
        vec![
            (Page::Local, "Carpeta local".to_owned(), IconName::HardDrive),
            (Page::Remote, t!("launcher.remote_title").to_string(), IconName::Globe),
        ]
    }
}
