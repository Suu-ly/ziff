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

pub fn register(cx: &App) -> anyhow::Result<()> {
    let faces: &[&'static [u8]] = &[
        include_bytes!("../assets/fonts/googlesans-regular.ttf"),
        include_bytes!("../assets/fonts/googlesans-medium.ttf"),
        include_bytes!("../assets/fonts/googlesans-semibold.ttf"),
        include_bytes!("../assets/fonts/manrope-regular.ttf"),
        include_bytes!("../assets/fonts/manrope-medium.ttf"),
        include_bytes!("../assets/fonts/manrope-semibold.ttf"),
        include_bytes!("../assets/fonts/inter-regular.ttf"),
        include_bytes!("../assets/fonts/inter-medium.ttf"),
        include_bytes!("../assets/fonts/inter-semibold.ttf"),
        include_bytes!("../assets/fonts/generalsans-regular.otf"),
        include_bytes!("../assets/fonts/generalsans-medium.otf"),
        include_bytes!("../assets/fonts/generalsans-semibold.otf"),
        include_bytes!("../assets/fonts/hind-regular.ttf"),
        include_bytes!("../assets/fonts/hind-medium.ttf"),
        include_bytes!("../assets/fonts/hind-semibold.ttf"),
        include_bytes!("../assets/fonts/hack.ttf"),
        include_bytes!("../assets/fonts/robotomono.ttf"),
        include_bytes!("../assets/fonts/jetbrainsmono.ttf"),
        include_bytes!("../assets/fonts/firacode.ttf"),
        include_bytes!("../assets/fonts/droidsansmono.ttf"),
    ];
    cx.text_system()
        .add_fonts(faces.iter().copied().map(Cow::Borrowed).collect())
}

pub fn code_families(cx: &App) -> Vec<&'static str> {
    let available = cx.text_system().all_font_names();
    CODE_FAMILIES
        .iter()
        .copied()
        .filter(|family| *family != "Consolas" || available.iter().any(|name| name == family))
        .collect()
}
