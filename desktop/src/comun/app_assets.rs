//! The app's icons. GPUI Kit's `Assets` embeds only its components' icons; the others BIX shows
//! are embedded here, each one by name (a few KB), and everything else falls back to `Assets`.
//! An icon missing from this list draws as an empty square: `every_icon_used_is_embedded`
//! catches it.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString, assets::Assets};

gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [BookOpen, Building, CalendarDays, Calculator, ChartGantt, ChartLine, Database, DatabaseZap, House, Languages, Laptop, Layers, Pencil, Printer, Search, Server, ShoppingCart, Unplug, Users]
);

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, path::Path};

    use gpui_kit::{AssetSource, assets::IconName};

    use super::AppAssets;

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
        icons_used(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut used);
        assert!(used.len() > 10, "the scan finds the icons: {used:?}");
        let missing: Vec<_> = IconName::ALL
            .iter()
            .filter(|icon| used.contains(&format!("{icon:?}")))
            .filter(|icon| AppAssets.load(icon.path().as_ref()).ok().flatten().is_none())
            .map(|icon| format!("{icon:?}"))
            .collect();
        assert!(missing.is_empty(), "add them to `icon_assets!`: {missing:?}");
    }
}
