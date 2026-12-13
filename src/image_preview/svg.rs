use super::{Decoded, IntrinsicSize, Key};
use gpui::RenderImage;
use resvg::{tiny_skia, usvg};
use std::sync::{Arc, LazyLock};

pub(super) const MAX_BYTES: usize = 4 * 1024 * 1024;

pub(super) fn rasterize(bytes: &[u8], key: Key) -> Option<Decoded> {
    if bytes.len() > MAX_BYTES {
        return None;
    }
    let source = std::str::from_utf8(bytes).ok()?;
    let options = usvg::Options {
        // Reviewed documents must never load files, nested images or remote resources.
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_string: Box::new(|_, _| None),
            resolve_data: Box::new(|_, _, _| None),
        },
        fontdb: if source.contains("<text") {
            static FONTS: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
                let mut db = usvg::fontdb::Database::new();
                db.load_system_fonts();
                Arc::new(db)
            });
            FONTS.clone()
        } else {
            Default::default()
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(source, &options).ok()?;
    let size = tree.size();
    let natural = IntrinsicSize {
        width: size.width(),
        height: size.height(),
    };
    // Rasterize small icons at their enlarged presentation size, up to 2x.
    let preferred = natural.preferred(key.blob);
    let density = key.decode_scale(preferred).min(2.);
    let scale = density * (preferred.height / natural.height);
    if !scale.is_finite() || scale <= 0. {
        return None;
    }
    let width = (preferred.width * density).clamp(1., key.width as f32) as u32;
    let height = (preferred.height * density).clamp(1., key.height as f32) as u32;
    let mut pixels = tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixels.as_mut(),
    );
    // GPUI expects unpremultiplied BGRA.
    let mut data = pixels.take();
    for pixel in data.as_chunks_mut::<4>().0 {
        let alpha = u32::from(pixel[3]);
        if alpha > 0 && alpha < 255 {
            for component in &mut pixel[..3] {
                *component = ((u32::from(*component) * 255 + alpha / 2) / alpha) as u8;
            }
        }
        pixel.swap(0, 2);
    }
    let image = image::RgbaImage::from_raw(width, height, data)?;
    Some(Decoded {
        image: RenderImage::new([image::Frame::new(image)]),
        natural,
        original_size: density >= 2.,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_scales_by_both_axes_and_rejects_untrusted_resources() {
        let key = Key {
            blob: super::super::Blob::svg_for_test(),
            width: 320,
            height: 240,
            byte_limit: 320 * 240 * 4,
        };
        let svg = |body: &str| {
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="200">{body}</svg>"#
            )
        };
        let source = svg(r#"<rect width="100" height="200" fill="red" opacity=".5"/>"#);
        let decoded = rasterize(source.as_bytes(), key).unwrap();
        assert_eq!(
            decoded.natural,
            IntrinsicSize {
                width: 100.,
                height: 200.
            }
        );
        let image = decoded.image;
        assert_eq!(image.size(0), gpui::size(120.into(), 240.into()));
        assert_eq!(&image.as_bytes(0).unwrap()[0..4], &[0, 0, 255, 128]);
        let wide = rasterize(
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 800 200"/>"#,
            key,
        )
        .unwrap();
        assert_eq!(wide.image.size(0), gpui::size(320.into(), 80.into()));
        assert!(rasterize(b"invalid", key).is_none());
        assert!(rasterize(&vec![b' '; MAX_BYTES + 1], key).is_none());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("red.svg");
        std::fs::write(&path, source).unwrap();
        let external = svg(&format!(
            r#"<image href="{}" width="100" height="200"/>"#,
            path.display()
        ));
        assert!(
            rasterize(external.as_bytes(), key)
                .unwrap()
                .image
                .as_bytes(0)
                .unwrap()
                .iter()
                .all(|b| *b == 0)
        );
    }
}
