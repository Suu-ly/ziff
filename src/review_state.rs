use crate::theme::{Palette, contrast, mix};
use std::borrow::Cow;

#[derive(Clone, Copy)]
pub enum ReviewState {
    NoRepository,
    NoChanges,
    EmptyGroup,
    Filtered,
    LoadError,
    NoNotes,
    NoFiles,
}

impl ReviewState {
    const ALL: [Self; 6] = [
        Self::NoRepository,
        Self::NoChanges,
        Self::Filtered,
        Self::LoadError,
        Self::NoNotes,
        Self::NoFiles,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::NoRepository => "Open a Git repository to start reviewing",
            Self::NoChanges => "No changes to review",
            Self::EmptyGroup => "No files in this group",
            Self::Filtered => "All files are filtered",
            Self::LoadError => "Couldn’t load comparison",
            Self::NoNotes => "Select text in a diff and choose Add note.",
            Self::NoFiles => "No files open",
        }
    }

    fn artwork(self) -> (&'static str, &'static str) {
        match self {
            Self::NoRepository => (
                "no-repository.svg",
                include_str!("../assets/review-states/no-repository.svg"),
            ),
            Self::NoChanges | Self::EmptyGroup => (
                "no-changes-to-review.svg",
                include_str!("../assets/review-states/no-changes-to-review.svg"),
            ),
            Self::Filtered => (
                "all-files-are-filtered.svg",
                include_str!("../assets/review-states/all-files-are-filtered.svg"),
            ),
            Self::LoadError => (
                "couldnt-load-comparison.svg",
                include_str!("../assets/review-states/couldnt-load-comparison.svg"),
            ),
            Self::NoNotes => (
                "no-notes.svg",
                include_str!("../assets/review-states/no-notes.svg"),
            ),
            Self::NoFiles => (
                "no-files-open.svg",
                include_str!("../assets/review-states/no-files-open.svg"),
            ),
        }
    }

    pub fn asset_path(self, palette: Palette) -> String {
        let (file, _) = self.artwork();
        let appearance = if palette.dark { "dark" } else { "light" };
        let ink = palette.dim;
        let folder = matches!(self, Self::NoRepository | Self::NoFiles);
        let paper = if folder { palette.layer } else { palette.bg };
        let (tint, accent) = match self {
            Self::LoadError => (palette.del_bg, palette.minus),
            _ => (palette.tint, decorative_stroke(palette)),
        };
        let blush = match self {
            Self::Filtered | Self::LoadError => 0,
            _ => blush_on(if folder { tint } else { paper }, palette),
        };
        format!(
            "review-states/{appearance}/{ink:06x}-{paper:06x}-{tint:06x}-{accent:06x}-{blush:06x}/{file}"
        )
    }
}

fn decorative_stroke(palette: Palette) -> u32 {
    // The outline tempers saturated accents. Keeping 62% of that ink gives
    // the small strokes at least 2:1 contrast on the built-in swatches.
    let ink = mix(palette.accent, palette.dim, 50);
    mix(palette.tint, ink, 62)
}

fn blush_on(face: u32, palette: Palette) -> u32 {
    let pink = if palette.dark { 0x704656 } else { 0xeecbd4 };
    // Back off strong accents before the pink turns purple, gray or brown.
    let tinted = (0..=8)
        .rev()
        .map(|amount| mix(pink, palette.accent, amount))
        .find(|color| {
            let [_, red, green, blue] = color.to_be_bytes();
            red > blue && blue > green
        })
        .unwrap_or(pink);

    // Keep the small cheeks distinct from the face without giving them text contrast.
    let end = if palette.dark { 0xffffff } else { 0 };
    (0..=100)
        .map(|amount| mix(tinted, end, amount))
        .find(|&color| contrast(color, face) >= 1.2)
        .unwrap_or(tinted)
}

pub fn asset(path: &str) -> Option<Cow<'static, [u8]>> {
    let (appearance, path) = path.split_once('/')?;
    let (colors, file) = path.split_once('/')?;
    let (_, svg) = ReviewState::ALL
        .into_iter()
        .map(ReviewState::artwork)
        .find(|(name, _)| *name == file)?;
    let style = stylesheet(colors, appearance)?;
    let svg = svg.trim_end().strip_suffix("</svg>")?;
    Some(Cow::Owned(format!("{svg}{style}</svg>").into_bytes()))
}

// The original presentation attributes keep the SVGs usable on their own.
// CSS overrides roles in one pass, even if a swatch matches another source color.
fn stylesheet(colors: &str, appearance: &str) -> Option<String> {
    let colors = colors.split('-').collect::<Vec<_>>();
    let [ink, paper, tint, accent, blush] = colors.as_slice() else {
        return None;
    };
    if !colors
        .iter()
        .all(|c| c.len() == 6 && c.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return None;
    }
    let pencil = match appearance {
        "light" => "",
        "dark" => DARK_PENCIL,
        _ => return None,
    };
    Some(format!(
        "<style>
            .outline {{ stroke: #{ink} }}
            .ink {{ fill: #{ink} }}
            .paper {{ fill: #{paper} }}
            .tint {{ fill: #{tint} }}
            .accent {{ stroke: #{accent} }}
            .blush {{ fill: #{blush} }}
            {pencil}
        </style>"
    ))
}

const DARK_PENCIL: &str = "
    .pencil-outline { stroke: #a8b5c8 }
    .graphite { fill: #a8b5c8 }
    .pencil-paper { fill: #222b39 }
    .pencil-body { fill: #4b3827 }
    .pencil-detail { stroke: #d3a677 }
";
