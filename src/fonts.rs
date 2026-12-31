use gpui::App;
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum InterfaceFont {
    #[default]
    GoogleSans,
    System,
    Manrope,
    GeneralSans,
    Hind,
    Inter,
}

impl InterfaceFont {
    pub const ALL: [Self; 6] = [
        Self::GoogleSans,
        Self::System,
        Self::Manrope,
        Self::GeneralSans,
        Self::Hind,
        Self::Inter,
    ];

    pub fn family(self) -> &'static str {
        match self {
            Self::System => ".SystemUIFont",
            _ => self.label(),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::GoogleSans => "Google Sans",
            Self::System => "macOS System",
            Self::Manrope => "Manrope",
            Self::GeneralSans => "General Sans",
            Self::Hind => "Hind",
            Self::Inter => "Inter",
        }
    }
}
pub const CODE_SAMPLE: &str = r#"const Review = ({
  login = "O0Il1", pct = 0
}) => (
  <output>
    @{login} | {pct >= 100
      ? "Done!" : `${pct}%`}
  </output>
);"#;

pub const DEFAULT_CODE: &str = "Menlo";
const CODE_FAMILIES: &[&str] = &[
    "Hack",
    "Roboto Mono",
    "JetBrains Mono",
    "Fira Code",
    "Menlo",
    "Consolas",
    "Droid Sans Mono",
];

const FACES: &[std::ops::Range<usize>] = &include!(concat!(env!("OUT_DIR"), "/font_ranges.rs"));
static FONT_DATA: std::sync::LazyLock<Vec<u8>> = std::sync::LazyLock::new(|| {
    let compressed = include_bytes!(concat!(env!("OUT_DIR"), "/fonts.zst"));
    zstd::bulk::decompress(compressed, FACES.last().unwrap().end).expect("Decode bundled fonts")
});

pub fn register(cx: &App) -> anyhow::Result<()> {
    let faces = FACES
        .iter()
        .map(|range| Cow::Borrowed(&FONT_DATA[range.clone()]))
        .collect();
    cx.text_system().add_fonts(faces)
}

pub fn code_families(cx: &App) -> Vec<&'static str> {
    let available = cx.text_system().all_font_names();
    CODE_FAMILIES
        .iter()
        .copied()
        .filter(|family| *family != "Consolas" || available.iter().any(|name| name == family))
        .collect()
}
