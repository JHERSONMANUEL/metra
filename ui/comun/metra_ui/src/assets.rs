//! The app's icons over GPUI Kit's: `Assets` embeds only its components' icons, so each app
//! embeds the others it shows (`gpui_kit::assets::icon_assets!`, by name) and asks them first.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString, assets::Assets};

/// `icons` (an app's own, from `icon_assets!`), then GPUI Kit's.
pub struct WithKit<T>(pub T);

impl<T: AssetSource> AssetSource for WithKit<T> {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match self.0.load(path)? {
            Some(bytes) => Ok(Some(bytes)),
            None => Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = Assets.list(path)?;
        paths.extend(self.0.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}
