//! Shared, revision-backed image data. Display state belongs to a card or tab.
mod playback;
mod raster;
mod svg;

use crate::{
    git::{File, Review},
    snapshot::TabId,
    viewer::Viewer,
};
use git2::{Oid, Repository};
use gpui::{App, AppContext, Context, RenderImage, Task};
use image::ImageFormat;
use playback::{Playback, Timeline};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

pub const HEIGHT: f32 = 240.;
const SVG_MIN_HEIGHT: f32 = 196.;
const CACHE_BYTES: usize = 48 * 1024 * 1024;
const MAX_IMAGES: usize = 64;
// Even a one-pixel image needs a header, label, padding and card spacing
// at the smallest supported zoom.
const MIN_CARD_HEIGHT: f32 = 64.;
const MAX_JOBS: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IntrinsicSize {
    pub width: f32,
    pub height: f32,
}

impl IntrinsicSize {
    // Apply the SVG preference before fitting to a pane or comparison column.
    // Raster pixels always correspond to one layout point at natural size.
    fn preferred(self, blob: Blob) -> Self {
        if !blob.svg() || self.height >= SVG_MIN_HEIGHT {
            return self;
        }
        Self {
            width: self.width * (SVG_MIN_HEIGHT / self.height),
            height: SVG_MIN_HEIGHT,
        }
    }

    pub fn fit(self, width: f32, height: f32) -> Self {
        let scale = (width / self.width).min(height / self.height).min(1.);
        Self {
            width: self.width * scale,
            height: self.height * scale,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Format {
    Svg,
    Raster(ImageFormat),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Blob {
    oid: Oid,
    format: Format,
}

impl Blob {
    pub fn regular(path: &Path, oid: &str) -> Option<Self> {
        let format = match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "svg" => Format::Svg,
            "jpg" | "jpeg" => Format::Raster(ImageFormat::Jpeg),
            "png" => Format::Raster(ImageFormat::Png),
            "gif" => Format::Raster(ImageFormat::Gif),
            "webp" => Format::Raster(ImageFormat::WebP),
            _ => return None,
        };
        Some(Self {
            oid: Oid::from_str(oid).ok()?,
            format,
        })
    }

    pub fn svg(self) -> bool {
        self.format == Format::Svg
    }

    #[cfg(test)]
    fn svg_for_test() -> Self {
        Self {
            oid: Oid::zero(),
            format: Format::Svg,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pair {
    pub target: Option<Blob>,
    pub source: Option<Blob>,
}

impl Pair {
    pub fn single(blob: Blob) -> Self {
        Self {
            target: None,
            source: Some(blob),
        }
    }

    fn from_file(f: &File) -> Option<Self> {
        let mut fields = f.versions.split_ascii_whitespace();
        let (old, new) = (fields.next()?, fields.next()?);
        let side = |mode: &str, path: &Path, oid: &str| match mode {
            "100644" | "100755" => Blob::regular(path, oid),
            _ => None,
        };
        let pair = Self {
            target: side(old, &f.before, fields.next()?),
            source: side(new, &f.path, fields.next()?),
        };
        (pair.target.is_some() || pair.source.is_some()).then_some(pair)
    }

    fn blobs(self) -> impl Iterator<Item = Blob> {
        [self.target, self.source].into_iter().flatten()
    }

    pub fn svg(self) -> bool {
        self.blobs().all(Blob::svg)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Location {
    Diff(usize),
    Tab(TabId),
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct Key {
    blob: Blob,
    width: u32,
    height: u32,
    byte_limit: usize,
}

impl Key {
    // Fixed resolution tiers keep layout animations independent from decoding.
    fn for_display(blob: Blob, location: Location, scale: f32) -> Self {
        let (width, height, byte_limit) = match location {
            Location::Diff(_) => (
                2048,
                ((HEIGHT * scale).ceil() as u32).clamp(1, 480),
                6 * 1024 * 1024,
            ),
            Location::Tab(_) => (
                2560,
                ((1152. * scale).ceil() as u32).clamp(1, 1920),
                20 * 1024 * 1024,
            ),
        };
        Self {
            blob,
            width,
            height,
            byte_limit,
        }
    }

    // Both edges can be partially visible. Even a screen full of animated
    // pairs must fit without continuously evicting and reloading its own rows.
    fn fit_diff_viewport(mut self, viewport_height: f32) -> Self {
        let cards = (viewport_height / MIN_CARD_HEIGHT).ceil() as usize + 1;
        self.byte_limit = self
            .byte_limit
            .min(CACHE_BYTES / (2 * cards).min(MAX_IMAGES));
        self
    }

    // Limit total pixels rather than cutting the width of wide, short images.
    fn decode_scale(self, size: IntrinsicSize) -> f32 {
        let pixels = (self.byte_limit / 4) as f64;
        let (width, height) = (size.width as f64, size.height as f64);
        (self.width as f64 / width)
            .min(self.height as f64 / height)
            .min((pixels / (width * height)).sqrt()) as f32
    }
}

struct Decoded {
    image: RenderImage,
    natural: IntrinsicSize,
    original_size: bool,
}

fn load(root: &Path, key: Key) -> Option<Decoded> {
    let repo = Repository::open(root).ok()?;
    let db = repo.odb().ok()?;
    let (bytes, kind) = db.read_header(key.blob.oid).ok()?;
    let limit = if key.blob.svg() {
        svg::MAX_BYTES
    } else {
        raster::MAX_BYTES
    };
    if bytes > limit || kind != git2::ObjectType::Blob {
        return None;
    }
    let blob = repo.find_blob(key.blob.oid).ok()?;
    match key.blob.format {
        Format::Svg => svg::rasterize(blob.content(), key),
        Format::Raster(format) => raster::decode(blob.content(), format, key),
    }
}

struct Cached {
    key: Key,
    image: Arc<RenderImage>,
    natural: IntrinsicSize,
    original_size: bool,
    bytes: usize,
    timeline: Timeline,
}

impl Cached {
    fn sufficient(&self, key: Key) -> bool {
        self.key.blob == key.blob
            && (self.original_size
                || (self.key.width >= key.width && self.key.height >= key.height))
    }
}

#[derive(Default)]
struct Images {
    items: VecDeque<Cached>,
    bytes: usize,
}

impl Images {
    fn get(&mut self, key: Key) -> Option<&Cached> {
        let index = self
            .items
            .iter()
            .rposition(|item| item.sufficient(key))
            .or_else(|| {
                self.items
                    .iter()
                    .rposition(|item| item.key.blob == key.blob)
            })?;
        let item = self.items.remove(index)?;
        self.items.push_back(item);
        self.items.back()
    }

    fn contains(&self, blob: Blob) -> bool {
        self.items.iter().any(|item| item.key.blob == blob)
    }

    fn insert(&mut self, key: Key, decoded: Decoded, cx: &mut App) {
        let image = Arc::new(decoded.image);
        let bytes = (0..image.frame_count())
            .map(|i| image.as_bytes(i).unwrap().len())
            .sum::<usize>();
        self.bytes += bytes;
        self.items.push_back(Cached {
            key,
            bytes,
            natural: decoded.natural,
            original_size: decoded.original_size,
            timeline: Timeline::new(&image),
            image,
        });
        while self.bytes > CACHE_BYTES || self.items.len() > MAX_IMAGES {
            let old = self.items.pop_front().unwrap();
            self.bytes -= old.bytes;
            cx.drop_image(old.image, None);
        }
    }
}

pub struct DisplayFrame {
    pub image: Arc<RenderImage>,
    pub preferred: IntrinsicSize,
    pub index: usize,
}

#[derive(Default)]
pub struct Previews {
    pairs: HashMap<usize, Pair>,
    // Retain row geometry even if scrolling evicts the underlying pixels.
    dimensions: HashMap<Blob, IntrinsicSize>,
    text: HashSet<usize>,
    failed: HashSet<Blob>,
    pending: HashMap<Key, Task<()>>,
    images: Images,
    players: HashMap<Location, Playback>,
}

impl Previews {
    pub fn reset(&mut self, previous: &Review, next: &Review) {
        self.pending.clear();
        self.failed.clear();
        let pairs: HashMap<_, _> = next
            .files
            .iter()
            .enumerate()
            .filter_map(|(i, file)| Some((i, Pair::from_file(file)?)))
            .collect();
        if (
            &previous.root,
            &previous.base,
            &previous.head,
            &previous.source,
            &previous.target,
        ) == (
            &next.root,
            &next.base,
            &next.head,
            &next.source,
            &next.target,
        ) {
            let paths: HashSet<&PathBuf> = self
                .text
                .iter()
                .filter_map(|i| previous.files.get(*i).map(|f| &f.path))
                .collect();
            self.text = pairs
                .keys()
                .filter(|i| paths.contains(&next.files[**i].path))
                .copied()
                .collect();
        } else {
            self.text.clear();
            self.players.clear();
        }
        let blobs: HashSet<_> = pairs.values().flat_map(|pair| pair.blobs()).collect();
        self.dimensions.retain(|blob, _| blobs.contains(blob));
        self.pairs = pairs;
    }

    pub fn preferred_size(&self, blob: Blob) -> Option<IntrinsicSize> {
        self.dimensions
            .get(&blob)
            .copied()
            .or_else(|| {
                self.images
                    .items
                    .iter()
                    .find(|item| item.key.blob == blob)
                    .map(|item| item.natural)
            })
            .map(|natural| natural.preferred(blob))
    }

    #[cfg(test)]
    pub fn cached_ids(&self) -> Vec<gpui::ImageId> {
        self.images.items.iter().map(|item| item.image.id).collect()
    }
    pub fn failed(&self, blob: Blob) -> bool {
        self.failed.contains(&blob)
    }
    pub fn loading(&self, blob: Blob) -> bool {
        !self.failed(blob) && !self.images.contains(blob)
    }

    pub fn pair(&self, file: usize) -> Option<Pair> {
        let pair = *self.pairs.get(&file)?;
        pair.blobs().any(|blob| !self.failed(blob)).then_some(pair)
    }

    pub fn showing(&self, file: usize) -> bool {
        !self.text.contains(&file) && self.pair(file).is_some()
    }

    pub fn show_text(&mut self, file: usize) -> bool {
        self.pairs.get(&file).is_some_and(|p| p.svg()) && self.text.insert(file)
    }

    pub fn show_preview(&mut self, file: usize) -> bool {
        self.text.remove(&file)
    }

    pub fn begin_frame(&mut self, now: Instant) {
        for clock in self.players.values_mut() {
            clock.suspend(now);
        }
    }

    #[cfg(test)]
    pub fn running(&self, location: Location) -> bool {
        self.players.get(&location).is_some_and(Playback::running)
    }

    pub fn playback(&self, location: Location, pair: Pair) -> Option<bool> {
        let animated = pair.blobs().any(|blob| {
            self.images
                .items
                .iter()
                .any(|item| item.key.blob == blob && item.timeline.animated())
        });
        animated.then(|| {
            self.players
                .get(&location)
                .is_some_and(|clock| clock.paused)
        })
    }

    pub fn toggle(&mut self, location: Location, now: Instant) {
        self.players.entry(location).or_default().toggle(now);
    }

    pub fn forget_tab(&mut self, id: TabId) {
        self.players.remove(&Location::Tab(id));
    }

    fn request(&mut self, root: &Path, key: Key, cx: &mut Context<Viewer>) {
        if self.pending.len() >= MAX_JOBS
            || self.pending.keys().any(|k| k.blob == key.blob)
            || self.failed(key.blob)
            || self.images.items.iter().any(|item| item.sufficient(key))
        {
            return;
        }
        let root = root.to_owned();
        let work = cx.background_spawn(async move { load(&root, key) });
        self.pending.insert(
            key,
            cx.spawn(async move |view, cx| {
                let result = work.await;
                let _ = view.update(cx, |v, cx| {
                    v.previews.pending.remove(&key);
                    if let Some(decoded) = result {
                        v.previews.images.insert(key, decoded, cx);
                    } else {
                        v.previews.failed.insert(key.blob);
                        v.image_failed(key.blob, cx);
                    }
                    cx.notify();
                });
            }),
        );
    }

    // The outgoing pane can paint cached pixels without touching LRU order,
    // starting a decode or resuming its animation clock.
    pub fn still_frame(&self, location: Location, blob: Blob) -> Option<DisplayFrame> {
        let cached = self
            .images
            .items
            .iter()
            .rev()
            .find(|item| item.key.blob == blob)?;
        let index = self
            .players
            .get(&location)
            .filter(|_| cached.timeline.animated())
            .map_or(0, |clock| clock.current_frame(&cached.timeline));
        Some(DisplayFrame {
            image: cached.image.clone(),
            preferred: cached.natural.preferred(blob),
            index,
        })
    }

    pub fn frame(
        &mut self,
        root: &Path,
        request: FrameRequest,
        cx: &mut Context<Viewer>,
    ) -> Option<DisplayFrame> {
        let FrameRequest {
            location,
            pair,
            blob,
            scale,
            active,
            viewport_height,
        } = request;
        let mut key = Key::for_display(blob, location, scale);
        if matches!(location, Location::Diff(_)) {
            key = key.fit_diff_viewport(viewport_height);
        }
        self.request(root, key, cx);
        let ready = pair
            .blobs()
            .all(|b| self.failed(b) || self.images.contains(b));
        let cached = self.images.get(key)?;
        if matches!(location, Location::Diff(_)) {
            self.dimensions.entry(blob).or_insert(cached.natural);
        }
        let index = if cached.timeline.animated() && ready {
            self.players
                .entry(location)
                .or_default()
                .frame(&cached.timeline, location, active, cx)
        } else {
            0
        };
        Some(DisplayFrame {
            image: cached.image.clone(),
            preferred: cached.natural.preferred(blob),
            index,
        })
    }
}

#[derive(Clone, Copy)]
pub struct FrameRequest {
    pub location: Location,
    pub pair: Pair,
    pub blob: Blob,
    pub scale: f32,
    pub active: bool,
    pub viewport_height: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_uses_document_points_independent_of_raster_density() {
        let natural = IntrinsicSize {
            width: 100.,
            height: 60.,
        };
        assert_eq!(natural.fit(1200., 900.), natural);
        assert_eq!(
            natural.fit(50., 240.),
            IntrinsicSize {
                width: 50.,
                height: 30.
            }
        );
        assert_eq!(
            natural.fit(900., 15.),
            IntrinsicSize {
                width: 25.,
                height: 15.
            }
        );
        let png = Blob::regular(Path::new("small.png"), &Oid::zero().to_string()).unwrap();
        assert_eq!(natural.preferred(png), natural);
    }

    #[test]
    fn svg_minimum_fits_both_axes_and_rasterizes_for_retina() {
        let blob = Blob::svg_for_test();
        let dimensions = |width, height| IntrinsicSize { width, height };
        let icon = dimensions(24., 24.).preferred(blob);
        assert_eq!(icon, dimensions(196., 196.));
        assert_eq!(icon.fit(500., 120.), dimensions(120., 120.));
        let wide = dimensions(100., 50.).preferred(blob);
        assert_eq!(wide, dimensions(392., 196.));
        assert_eq!(wide.fit(250., HEIGHT), dimensions(250., 125.));
        let normal = dimensions(200., 220.);
        assert_eq!(normal.preferred(blob), normal);
        let tall = dimensions(300., 600.).preferred(blob);
        assert_eq!(tall.fit(800., HEIGHT), dimensions(120., 240.));
        assert_eq!(tall.fit(800., 900.), tall);
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50"/>"#;
        for scale in [1., 2.] {
            for location in [Location::Diff(0), Location::Tab(TabId(0))] {
                let decoded = svg::rasterize(svg, Key::for_display(blob, location, scale)).unwrap();
                assert_eq!(decoded.natural, dimensions(100., 50.));
                let pixels = decoded.image.size(0);
                assert!(pixels.width.0 as f32 >= wide.width * scale);
                assert!(pixels.height.0 as f32 >= wide.height * scale);
            }
        }
    }

    #[test]
    fn visible_pairs_fit_the_cache_on_tall_displays() {
        for height in [900., 1440., 2160., 3000.] {
            let key = Key::for_display(Blob::svg_for_test(), Location::Diff(0), 2.)
                .fit_diff_viewport(height);
            let slots = (2 * ((height / MIN_CARD_HEIGHT).ceil() as usize + 1)).min(MAX_IMAGES);
            assert!(key.byte_limit * slots <= CACHE_BYTES);
            let size = IntrinsicSize {
                width: 2048.,
                height: 480.,
            };
            let scale = key.decode_scale(size);
            assert!(
                (size.width * scale).floor() * (size.height * scale).floor() * 4.
                    <= key.byte_limit as f32
            );
        }
    }

    #[gpui::test]
    fn dense_preview_rows_share_the_cache(cx: &mut gpui::TestAppContext) {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="20"/>"#;
        let mut images = Images::default();
        let mut ids = Vec::new();
        for i in 0..MAX_IMAGES {
            let blob = Blob {
                oid: Oid::from_bytes(&[i as u8; 20]).unwrap(),
                format: Format::Svg,
            };
            let key = Key::for_display(blob, Location::Diff(i / 2), 2.).fit_diff_viewport(2160.);
            let decoded = svg::rasterize(svg, key).unwrap();
            ids.push((key, decoded.image.id));
            cx.update(|cx| images.insert(key, decoded, cx));
        }
        assert!(images.bytes <= CACHE_BYTES);
        for (key, id) in ids {
            assert_eq!(images.get(key).unwrap().image.id, id);
        }
    }

    #[gpui::test]
    fn cache_reuses_full_size_rasters_and_charges_all_frames(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let mut images = Images::default();
            let blob = Blob::regular(Path::new("photo.JpEg"), &Oid::zero().to_string()).unwrap();
            let key = Key::for_display(blob, Location::Diff(0), 1.);
            let frames = (0..3)
                .map(|_| image::Frame::new(image::RgbaImage::new(13, 9)))
                .collect::<Vec<_>>();
            images.insert(
                key,
                Decoded {
                    image: RenderImage::new(frames),
                    natural: IntrinsicSize {
                        width: 13.,
                        height: 9.,
                    },
                    original_size: true,
                },
                cx,
            );
            assert_eq!(images.bytes, 3 * 13 * 9 * 4);
            let tab = Key::for_display(blob, Location::Tab(TabId(1)), 2.);
            assert!(images.get(tab).unwrap().sufficient(tab));
            for i in 0..65 {
                let key = Key {
                    width: i + 1,
                    ..key
                };
                images.insert(
                    key,
                    Decoded {
                        image: RenderImage::new([image::Frame::new(image::RgbaImage::new(2, 1))]),
                        natural: IntrinsicSize {
                            width: 2.,
                            height: 1.,
                        },
                        original_size: false,
                    },
                    cx,
                );
            }
            assert_eq!(images.items.len(), 64);
            assert_eq!(images.bytes, 64 * 8);
            assert!(!images.get(tab).unwrap().sufficient(tab));
        });
    }
}
