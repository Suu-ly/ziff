use std::{env, fs, io, path::PathBuf};

const FONTS: &[&str] = &[
    "googlesans-regular.ttf",
    "googlesans-medium.ttf",
    "googlesans-semibold.ttf",
    "manrope-regular.ttf",
    "manrope-medium.ttf",
    "manrope-semibold.ttf",
    "inter-regular.ttf",
    "inter-medium.ttf",
    "inter-semibold.ttf",
    "generalsans-regular.otf",
    "generalsans-medium.otf",
    "generalsans-semibold.otf",
    "hind-regular.ttf",
    "hind-medium.ttf",
    "hind-semibold.ttf",
    "hack.ttf",
    "robotomono.ttf",
    "jetbrainsmono.ttf",
    "firacode.ttf",
    "droidsansmono.ttf",
];

fn main() -> io::Result<()> {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut data = Vec::new();
    let mut faces = Vec::new();

    // Compress together so weights of the same family share repeated data.
    for name in FONTS {
        let path = format!("assets/fonts/{name}");
        println!("cargo:rerun-if-changed={path}");
        let start = data.len();
        data.extend(fs::read(path)?);
        faces.push(start..data.len());
    }

    fs::write(out.join("fonts.zst"), zstd::bulk::compress(&data, 19)?)?;
    fs::write(out.join("font_ranges.rs"), format!("{faces:?}"))
}
