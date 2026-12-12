use anyhow::{Context, Result, ensure};
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg,
};
use std::{fs, process::Command};

fn main() -> Result<()> {
    let output = std::env::args_os()
        .nth(1)
        .context("Expected an output .icns path")?;
    let tree = usvg::Tree::from_data(
        include_bytes!("../assets/app-icon.svg"),
        &usvg::Options::default(),
    )?;
    let temp = tempfile::tempdir()?;
    let iconset = temp.path().join("AppIcon.iconset");
    fs::create_dir(&iconset)?;
    for size in [16, 32, 128, 256, 512] {
        for (scale, suffix) in [(1, ""), (2, "@2x")] {
            let pixels = size * scale;
            let mut pixmap = Pixmap::new(pixels, pixels).context("Invalid icon size")?;
            let transform = Transform::from_scale(
                pixels as f32 / tree.size().width(),
                pixels as f32 / tree.size().height(),
            );
            resvg::render(&tree, transform, &mut pixmap.as_mut());
            pixmap.save_png(iconset.join(format!("icon_{size}x{size}{suffix}.png")))?;
        }
    }
    let status = Command::new("/usr/bin/iconutil")
        .args(["-c", "icns", "-o"])
        .arg(output)
        .arg(iconset)
        .status()?;
    ensure!(status.success(), "iconutil exited with {status}");
    Ok(())
}
