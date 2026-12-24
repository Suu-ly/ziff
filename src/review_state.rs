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

    pub fn asset_path(self, dark: bool) -> String {
        let appearance = if dark { "dark" } else { "light" };
        let (file, _) = self.artwork();
        format!("review-states/{appearance}/{file}")
    }
}

pub fn outline(dark: bool) -> u32 {
    if dark { 0xa8b5c8 } else { 0x526172 }
}

pub fn asset(path: &str) -> Option<Cow<'static, [u8]>> {
    let (appearance, file) = path.split_once('/')?;
    let (_, svg) = ReviewState::ALL
        .into_iter()
        .map(ReviewState::artwork)
        .find(|(name, _)| *name == file)?;
    match appearance {
        "light" => Some(Cow::Borrowed(svg.as_bytes())),
        "dark" => Some(Cow::Owned(dark_svg(svg).into_bytes())),
        _ => None,
    }
}

fn dark_svg(svg: &str) -> String {
    let light_outline = format!("#{:06x}", outline(false));
    let dark_outline = format!("#{:06x}", outline(true));
    [
        ("#fbfcff", "#1a2330"), // Paper
        ("#d8eee3", "#21413c"), // Mint fill
        ("#528d72", "#7bb69d"), // Mint accent
        ("#e8e3f6", "#352c4c"), // Lavender fill
        ("#d9e9f7", "#253d53"), // Blue fill
        ("#5685ad", "#83aed4"), // Blue accent
        ("#f8e3dc", "#432e34"), // Coral fill
        ("#bd6b58", "#dfa18e"), // Coral accent
        ("#f7e8ca", "#4b3827"), // Gold fill
        ("#ad7139", "#d3a677"), // Gold accent
        ("#eecbd4", "#704656"), // Pink blush
        // These areas inherit a transparent fill in the light artwork.
        ("class=\"notes-paper\"", "fill=\"#222b39\""),
    ]
    .into_iter()
    .fold(
        svg.replace(&light_outline, &dark_outline),
        |svg, (light, dark)| svg.replace(light, dark),
    )
}
