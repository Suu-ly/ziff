use crate::zoom::dp;
use gpui::{AssetSource, SharedString, Styled, Svg, rgb, svg};
use std::borrow::Cow;

pub struct TablerAssets;

pub(crate) const LIGHT_STROKE: f32 = 1.25;

fn stroke_width(prefix: &str, file: &str) -> Option<f32> {
    let size = match prefix {
        "tabler/10" => 10.,
        "tabler/12" | "tabler/tree/12" => 12.,
        "tabler/16" => 16.,
        "tabler/24" => 24.,
        _ => return None,
    };
    let weight = match (prefix, file) {
        ("tabler/tree/12", "file-plus.svg" | "file-export.svg" | "file-minus.svg") => LIGHT_STROKE,
        (
            "tabler/12",
            "history.svg" | "user.svg" | "git-compare.svg" | "file.svg" | "letter-case.svg"
            | "letter-spacing.svg" | "regex.svg" | "info-circle.svg",
        ) => LIGHT_STROKE,
        _ => 1.5,
    };
    Some(weight * 24. / size)
}

macro_rules! tabler_icons {
    ($( $variant:ident => ($name:literal, $size:literal) ),+ $(,)?) => {
        #[derive(Clone, Copy)]
        pub enum Symbol { $( $variant ),+ }

        impl Symbol {
            fn asset(self) -> (&'static str, u8) {
                match self { $(Self::$variant => (concat!($name, ".svg"), $size)),+ }
            }
        }
        impl AssetSource for TablerAssets {
            fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
                if let Some(file) = path.strip_prefix("bearded/") {
                    return Ok(crate::file_icons::asset(file));
                }
                if let Some(file) = path.strip_prefix("review-states/") {
                    return Ok(crate::review_state::asset(file));
                }
                let logo: Option<&'static [u8]> = match path {
                    "editors/cursor.svg" => Some(include_bytes!("../assets/editors/cursor.svg")),
                    "editors/vscode.svg" => Some(include_bytes!("../assets/editors/vscode.svg")),
                    "editors/antigravity.svg" => Some(include_bytes!("../assets/editors/antigravity.svg")),
                    _ => None,
                };
                if let Some(bytes) = logo { return Ok(Some(Cow::Borrowed(bytes))); }
                let Some((prefix,file)) = path.rsplit_once('/') else { return Ok(None) };
                let Some(width) = stroke_width(prefix, file) else { return Ok(None) };
                let source = match file {
                    $(concat!($name, ".svg") => include_str!(concat!("../assets/tabler/", $name, ".svg")),)+
                    _ => return Ok(None),
                };
                let stroke = format!("stroke-width=\"{width}\"");
                Ok(Some(source.replace("stroke-width=\"2\"", &stroke).into_bytes().into()))
            }
            fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
                Ok(if path.trim_end_matches('/') == "tabler" {
                    vec![$(format!("tabler/{}/{}", $size, Symbol::$variant.asset().0).into()),+]
                } else { Vec::new() })
            }
        }
    }
}

tabler_icons! {
    AlertTriangle => ("alert-triangle", 12),
    Diff => ("git-compare", 12),
    File => ("file", 16),
    FileImport => ("file-import", 16),
    Close => ("x", 16),
    CategoryPlus => ("category-plus", 16),
    Plus => ("plus", 16),
    Eye => ("eye", 16),
    FoldDown => ("fold-down", 16),
    FoldUp => ("fold-up", 16),
    FolderOpen => ("folder", 16),
    FolderClosed => ("folder-filled", 16),
    Renamed => ("file-export", 16),
    Resolve => ("circle-check", 16),
    Filters => ("filter", 16),
    Message => ("message", 16),
    Settings => ("settings", 16),
    InfoCircle => ("info-circle", 12),
    Split => ("layout-columns", 16),
    Find => ("search", 16),
    LetterCase => ("letter-case", 16),
    LetterSpacing => ("letter-spacing", 16),
    Regex => ("regex", 16),
    Inline => ("layout-rows", 16),
    Svg => ("svg", 16),
    Play => ("player-play", 16),
    Pause => ("player-pause", 16),
    AlignLeft => ("align-left", 16),
    Collapse => ("viewport-short", 16),
    HideSidebar => ("layout-sidebar-left-collapse",16),
    ShowSidebar => ("layout-sidebar-left-expand",16),
    Expand => ("viewport-tall", 16),
    Previous => ("chevron-up", 12),
    Next => ("chevron-down", 12),
    Disclosure => ("chevron-right", 12),
    Check => ("check", 16),
    Cloud => ("cloud", 16),
    CloudDownload => ("cloud-download", 12),
    Eraser => ("eraser", 16),
    Branch => ("git-branch", 16),
    History => ("history", 12),
    User => ("user", 12),
    UncommittedChanges => ("git-pull-request-draft", 16),
    Worktree => ("tree", 16),
    Loading => ("loader-2", 12),
    SourceCode => ("source-code", 16),
    Open => ("external-link", 16),
    Refresh => ("refresh", 16),
    Added => ("file-plus", 16),
    Deleted => ("file-minus", 16),
    Moved => ("arrow-right", 12),
    Copy => ("copy", 16),
    Edit => ("pencil", 16),
    Delete => ("trash", 16),
    Reopen => ("arrow-back-up", 16),
    AddNote => ("message-plus", 16),
    Annotation => ("message-circle", 12),
}

impl Symbol {
    pub fn icon(self, color: u32) -> Svg {
        self.icon_at(color, self.asset().1)
    }
    pub fn icon_at(self, color: u32, size: u8) -> Svg {
        Self::render(self.path_at(size), color, size)
    }

    // GPUI caches by path. The same 12px badges in Quick Open and notes
    // keep their regular weight.
    pub fn tree_badge(self, color: u32) -> Svg {
        Self::render(
            format!("tabler/tree/12/{}", self.asset().0).into(),
            color,
            12,
        )
    }

    fn render(path: SharedString, color: u32, size: u8) -> Svg {
        svg()
            .path(path)
            .size(dp(f32::from(size)))
            .flex_shrink_0()
            .text_color(rgb(color))
    }

    pub(crate) fn path_at(self, size: u8) -> SharedString {
        let (path, _) = self.asset();
        format!("tabler/{size}/{path}").into()
    }
}
