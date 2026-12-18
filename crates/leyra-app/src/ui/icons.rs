//! Icons: the kit's default bundle plus the few extra Lucide icons Leyra draws (only these are
//! embedded, not the whole catalog).

use std::borrow::Cow;

use gpui_kit::{AssetSource, SharedString};

gpui_kit::assets::icon_assets!(
    pub ExtraIcons,
    [Trash, House, RotateCcwClock, Download, Share2, LayoutTemplate, Puzzle, Table2, Server, Laptop, Users, LogOut, FilePlus, Archive, ArchiveRestore, Database, Folder, GripVertical, UserPlus]
);

pub use gpui_kit::assets::IconName as Lucide;

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}
