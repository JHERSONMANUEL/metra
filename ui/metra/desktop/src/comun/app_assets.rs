//! The app's icons and embedded brand images. GPUI Kit's `Assets` embeds only its components'
//! icons; Metra's extra icons and brand artwork are served zero-copy (`Cow::Borrowed`) here so
//! they never duplicate bytes on the heap.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};
use metra_ui::assets::WithKit;

gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        BookOpen,
        BrushCleaning,
        Calculator,
        ChartGantt,
        ChartLine,
        Clock,
        Cloud,
        CloudSync,
        Database,
        DatabaseBackup,
        Download,
        ExternalLink,
        FileInput,
        GitBranch,
        House,
        Languages,
        Layers,
        MapPin,
        Minimize2,
        Pencil,
        Printer,
        Scissors,
        Search,
        Server,
        ShoppingCart,
        Unplug,
        Upload,
        Users
    ]
);

pub(crate) const BRAND_ICON_PATH: &str = "brand/metra-icon.png";
pub(crate) const BRAND_HERO_ICON_PATH: &str = "brand/metra-icon-hero.png";

struct BrandAssets;

impl AssetSource for BrandAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let bytes: Option<&'static [u8]> = match path {
            BRAND_ICON_PATH => Some(include_bytes!("../../assets/metra-icon.png")),
            BRAND_HERO_ICON_PATH => Some(include_bytes!("../../assets/metra-icon-hero.png")),
            _ => None,
        };
        if let Some(bytes) = bytes {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        WithKit(ExtraIcons).load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        WithKit(ExtraIcons).list(path)
    }
}

/// Metra's brand artwork and icons, then GPUI Kit's.
pub(crate) fn app_assets() -> impl AssetSource {
    BrandAssets
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, path::Path};

    use gpui_kit::{AssetSource, assets::IconName};

    use super::BrandAssets;

    fn icons_used(folder: &Path, names: &mut BTreeSet<String>) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                icons_used(&path, names);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let code = std::fs::read_to_string(&path).unwrap();
                for (at, _) in code.match_indices("IconName::") {
                    let rest = &code[at + "IconName::".len()..];
                    let name: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
                    if name.starts_with(|c: char| c.is_ascii_uppercase()) && name != "ALL" {
                        names.insert(name);
                    }
                }
            }
        }
    }

    /// Every icon the screens name is embedded: one that is not draws as an empty square.
    #[test]
    fn every_icon_used_is_embedded() {
        let mut used = BTreeSet::new();
        let ui_root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
        for crate_dir in ["comun/metra_ui", "comun/metra_app", "metra/ui_presupuesto", "metra/ui_cronograma", "metra/desktop"] {
            icons_used(&ui_root.join(crate_dir).join("src"), &mut used);
        }
        assert!(used.len() > 10, "the scan finds the icons: {used:?}");
        let missing: Vec<_> = IconName::ALL
            .iter()
            .filter(|icon| used.contains(&format!("{icon:?}")))
            .filter(|icon| BrandAssets.load(icon.path().as_ref()).ok().flatten().is_none())
            .map(|icon| format!("{icon:?}"))
            .collect();
        assert!(missing.is_empty(), "add them to `icon_assets!`: {missing:?}");
    }
}
