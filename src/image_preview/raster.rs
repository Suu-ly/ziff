//! Decode untrusted Git blobs on a worker. Bound both the input canvas and the
//! retained frames, including animations whose compressed size is very small.
use super::{Decoded, IntrinsicSize, Key};
use image::{
    AnimationDecoder, DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, Limits,
    codecs::{gif::GifDecoder, webp::WebPDecoder},
    imageops,
    metadata::Orientation,
};
use std::io::Cursor;

pub(super) const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_PIXELS: u64 = 24 * 1024 * 1024;
const MAX_FRAMES: usize = 2048;
const MAX_FRAME_PIXELS: u64 = 512 * 1024 * 1024;

fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(MAX_PIXELS * 4);
    limits
}

fn validate(decoder: &mut impl ImageDecoder) -> Option<u64> {
    decoder.set_limits(limits()).ok()?;
    let (w, h) = decoder.dimensions();
    let pixels = u64::from(w) * u64::from(h);
    (pixels > 0 && pixels <= MAX_PIXELS && decoder.total_bytes() <= MAX_PIXELS * 4)
        .then_some(pixels)
}

pub(super) fn decode(bytes: &[u8], format: ImageFormat, key: Key) -> Option<Decoded> {
    if bytes.len() > MAX_BYTES || image::guess_format(bytes).ok()? != format {
        return None;
    }
    let input = Cursor::new(bytes);
    match format {
        ImageFormat::Gif => animation(GifDecoder::new(input).ok()?, key),
        ImageFormat::WebP => {
            let decoder = WebPDecoder::new(input).ok()?;
            if decoder.has_animation() {
                animation(decoder, key)
            } else {
                still(decoder, key)
            }
        }
        ImageFormat::Jpeg | ImageFormat::Png => {
            let mut reader = ImageReader::with_format(input, format);
            reader.limits(limits());
            still(reader.into_decoder().ok()?, key)
        }
        _ => None,
    }
}

fn still(mut decoder: impl ImageDecoder, key: Key) -> Option<Decoded> {
    validate(&mut decoder)?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    let mut buffer = FrameBuffer::new(key, image.width(), image.height());
    buffer.push(Frame::new(image.into_rgba8()));
    buffer.finish()
}

fn animation<'a>(
    mut decoder: impl ImageDecoder + AnimationDecoder<'a>,
    key: Key,
) -> Option<Decoded> {
    let pixels = validate(&mut decoder)?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut buffer = None;
    for (i, frame) in decoder.into_frames().enumerate() {
        if i >= MAX_FRAMES || pixels * (i as u64 + 1) > MAX_FRAME_PIXELS {
            return None;
        }
        let frame = frame.ok()?;
        let delay = frame.delay();
        let mut image = DynamicImage::ImageRgba8(frame.into_buffer());
        image.apply_orientation(orientation);
        let buffer =
            buffer.get_or_insert_with(|| FrameBuffer::new(key, image.width(), image.height()));
        buffer.push(Frame::from_parts(image.into_rgba8(), 0, 0, delay));
    }
    buffer?.finish()
}

// A decoder yields composited frames one at a time. If their aggregate size
// would exceed the budget, reduce the resolution in steps, preserving timing.
struct FrameBuffer {
    frames: Vec<Frame>,
    original: (u32, u32),
    size: (u32, u32),
    budget: usize,
}

impl FrameBuffer {
    fn new(key: Key, w: u32, h: u32) -> Self {
        let scale = key
            .decode_scale(IntrinsicSize {
                width: w as f32,
                height: h as f32,
            })
            .min(1.);
        let dimension = |v| ((v as f32 * scale) as u32).max(1);
        Self {
            frames: Vec::new(),
            size: (dimension(w), dimension(h)),
            original: (w, h),
            budget: key.byte_limit,
        }
    }

    fn push(&mut self, mut frame: Frame) {
        let (w, h) = self.size;
        if (self.frames.len() + 1) * w as usize * h as usize * 4 > self.budget {
            let shrink = |n: u32| ((n as f64 * std::f64::consts::FRAC_1_SQRT_2) as u32).max(1);
            self.size = (shrink(w), shrink(h));
            for old in &mut self.frames {
                shrink_frame(old, self.size);
            }
        }
        shrink_frame(&mut frame, self.size);
        // GPUI's atlas expects straight-alpha BGRA.
        for pixel in frame.buffer_mut().pixels_mut() {
            pixel.0.swap(0, 2);
        }
        self.frames.push(frame);
    }

    fn finish(self) -> Option<Decoded> {
        (!self.frames.is_empty()).then(|| Decoded {
            image: gpui::RenderImage::new(self.frames),
            natural: IntrinsicSize {
                width: self.original.0 as f32,
                height: self.original.1 as f32,
            },
            original_size: self.size == self.original,
        })
    }
}

fn shrink_frame(frame: &mut Frame, (width, height): (u32, u32)) {
    if frame.buffer().dimensions() != (width, height) {
        *frame.buffer_mut() = imageops::thumbnail(frame.buffer(), width, height);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image_preview::{Blob, Location};
    use image::{Delay, Rgba, RgbaImage, codecs::jpeg::JpegEncoder};

    fn key() -> Key {
        Key::for_display(Blob::svg_for_test(), Location::Diff(0), 1.)
    }

    #[test]
    fn checks_signature_limits_and_jpeg_orientation() {
        let mut jpeg = Vec::new();
        JpegEncoder::new(&mut jpeg)
            .encode(
                &[255, 0, 0, 255, 0, 0],
                2,
                1,
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();
        // APP1 EXIF, little-endian TIFF with orientation 6 (90 degrees clockwise).
        let exif = b"\xff\xe1\0\x22Exif\0\0II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        jpeg.splice(2..2, exif.iter().copied());
        let decoded = decode(&jpeg, ImageFormat::Jpeg, key()).unwrap();
        assert_eq!(
            decoded.natural,
            IntrinsicSize {
                width: 1.,
                height: 2.
            }
        );
        assert_eq!(decoded.image.size(0), gpui::size(1.into(), 2.into()));
        assert!(decode(&jpeg, ImageFormat::Png, key()).is_none());
        assert!(
            decode(
                b"GIF89a\xff\xff\xff\xff\x00\x00\x00\x3b",
                ImageFormat::Gif,
                key()
            )
            .is_none()
        );
        assert!(
            decode(
                b"version https://git-lfs.github.com/spec/v1",
                ImageFormat::Png,
                key()
            )
            .is_none()
        );
    }

    #[test]
    fn bounded_frame_buffer_preserves_alpha_color_and_delays() {
        let mut buffer = FrameBuffer::new(key(), 64, 64);
        buffer.budget = 64 * 64 * 4;
        for i in 1..=16 {
            buffer.push(Frame::from_parts(
                RgbaImage::from_pixel(64, 64, Rgba([200, 20, 0, 128])),
                0,
                0,
                Delay::from_numer_denom_ms(i * 10, 1),
            ));
            assert!(
                buffer
                    .frames
                    .iter()
                    .map(|f| f.buffer().len())
                    .sum::<usize>()
                    <= buffer.budget
            );
        }
        let decoded = buffer.finish().unwrap();
        assert_eq!(
            decoded.natural,
            IntrinsicSize {
                width: 64.,
                height: 64.
            }
        );
        let image = decoded.image;
        assert_eq!(image.frame_count(), 16);
        for i in 0..16 {
            assert_eq!(&image.as_bytes(i).unwrap()[..4], &[0, 20, 200, 128]);
            assert_eq!(image.delay(i).numer_denom_ms(), ((i as u32 + 1) * 10, 1));
            assert_eq!(image.size(i), image.size(0));
        }
    }

    #[test]
    fn animated_webp_keeps_composited_frames_and_delays() {
        use image::codecs::webp::WebPEncoder;

        fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
            out.extend_from_slice(tag);
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(data);
            if !data.len().is_multiple_of(2) {
                out.push(0);
            }
        }
        // Wrap two independent 1x1 lossless frames in an animated WebP container.
        let mut payload = b"WEBP".to_vec();
        chunk(&mut payload, b"VP8X", &[2, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        chunk(&mut payload, b"ANIM", &[0; 6]);
        for red in [30, 80] {
            let mut data = Vec::new();
            WebPEncoder::new_lossless(&mut data)
                .encode(&[red, 0, 10], 1, 1, image::ExtendedColorType::Rgb8)
                .unwrap();
            let mut frame = vec![0; 16];
            frame[12] = red;
            frame.extend_from_slice(&data[12..]);
            chunk(&mut payload, b"ANMF", &frame);
        }
        let mut webp = vec![];
        chunk(&mut webp, b"RIFF", &payload);
        let key = Key::for_display(
            Blob::regular(
                std::path::Path::new("a.WEBP"),
                &git2::Oid::zero().to_string(),
            )
            .unwrap(),
            Location::Diff(0),
            1.,
        );
        let image = decode(&webp, ImageFormat::WebP, key).unwrap().image;
        assert_eq!(image.frame_count(), 2);
        for (i, red) in [30, 80].into_iter().enumerate() {
            assert_eq!(image.as_bytes(i).unwrap(), &[10, 0, red, 255]);
            assert_eq!(image.delay(i).numer_denom_ms(), (u32::from(red), 1));
        }
    }
}
