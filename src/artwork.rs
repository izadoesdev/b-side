use crate::{Library, Player, Tab};
use futures_util::{StreamExt, stream};
use gpui::{App, Context, Div, RenderImage, div, img, prelude::*, px, rgb};
use image::{Frame, ImageReader};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::Cursor,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

pub(crate) const MAX_BYTES: usize = 5 * 1024 * 1024;
const WARM: usize = 24;
const BAYER: [[i32; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub enum Finish {
    #[default]
    Color,
    Ink,
    Original,
}
impl Finish {
    pub fn next(self) -> Self {
        match self {
            Self::Color => Self::Ink,
            Self::Ink => Self::Original,
            Self::Original => Self::Color,
        }
    }
}

struct Preload {
    sender: smol::channel::Sender<Arc<Library>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Preload {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub struct Artwork {
    generation: u64,
    swatch: Option<(gpui::ImageId, gpui::Rgba)>,
    backdrop: Option<(gpui::ImageId, gpui::Entity<Backdrop>)>,
    cache: Arc<Cache>,
    prefetch: Option<Preload>,
    viewport: Option<(std::ops::Range<usize>, usize)>,
    warm: VecDeque<(String, bool)>,
    pending: HashMap<String, bool>,
    failed: HashSet<String>,
    capacity: usize,
    images: HashMap<String, (Arc<RenderImage>, u64)>,
    access: u64,
}

impl Artwork {
    pub fn new() -> Self {
        Self {
            generation: 0,
            swatch: None,
            backdrop: None,
            cache: Arc::new(Cache::new()),
            prefetch: None,
            viewport: None,
            warm: VecDeque::new(),
            pending: HashMap::new(),
            failed: HashSet::new(),
            capacity: WARM,
            images: HashMap::new(),
            access: 0,
        }
    }

    pub fn stop_preloading(&mut self) {
        self.prefetch = None;
    }

    pub fn reset(&mut self, cx: &mut App) {
        self.generation += 1;
        self.pending.clear();
        self.invalidate_viewport();
        self.access = 0;
        if let Some((_, image)) = self.backdrop.take() {
            cx.drop_image(image.read(cx).texture.clone(), None);
        }
        for (_, (image, _)) in self.images.drain() {
            cx.drop_image(image, None);
        }
    }

    pub fn swatch(&mut self, url: &str) -> Option<gpui::Rgba> {
        let (image, _) = self.images.get(url)?;
        if let Some((id, color)) = self.swatch
            && image.id == id
        {
            return Some(color);
        }
        let [b, g, r] = cover_ink(image)?;
        let color = gpui::Rgba {
            r: r as f32 / 255.,
            g: g as f32 / 255.,
            b: b as f32 / 255.,
            a: 1.,
        };
        self.swatch = Some((image.id, color));
        Some(color)
    }

    pub fn backdrop(
        &mut self,
        url: &str,
        playing: bool,
        cx: &mut App,
    ) -> Option<gpui::Entity<Backdrop>> {
        let (cover, _) = self.images.get(url)?;
        if let Some((id, view)) = &self.backdrop
            && *id == cover.id
        {
            if view.read(cx).playing != playing {
                view.update(cx, |bg, cx| {
                    bg.playing = playing;
                    cx.notify()
                });
            }
            return Some(view.clone());
        }
        let texture = blurred_cover(cover)?;
        let view = cx.new(|_| Backdrop {
            texture,
            playing,
            phase: 0.,
            tick: None,
        });
        if let Some((_, old)) = self.backdrop.replace((cover.id, view.clone())) {
            let texture = old.read(cx).texture.clone();
            cx.defer(move |cx| cx.drop_image(texture, None));
        }
        Some(view)
    }

    pub fn invalidate_viewport(&mut self) {
        self.viewport = None;
        self.warm.clear();
    }

    pub fn retry(&mut self) {
        self.invalidate_viewport();
        self.failed.clear();
    }

    fn needs_fetch(&self, url: &str) -> bool {
        !url.is_empty()
            && !self.images.contains_key(url)
            && !self.pending.contains_key(url)
            && !self.failed.contains(url)
    }

    fn insert(&mut self, url: String, image: Arc<RenderImage>) {
        self.access += 1;
        self.images.insert(url, (image, self.access));
    }

    // Scan the small cache only when inserting, never for each cover in every frame.
    fn evict(&mut self, playing: &str, queue: &[crate::Playback]) -> Option<Arc<RenderImage>> {
        if self.images.len() <= self.capacity {
            return None;
        }
        let (key, _) = self
            .images
            .iter()
            .filter(|(url, _)| {
                url.as_str() != playing
                    && !queue
                        .iter()
                        .take(crate::QUEUE_LOOKAHEAD)
                        .any(|t| t.cover == **url)
            })
            .min_by_key(|(_, (_, accessed))| *accessed)?;
        self.images.remove(&key.clone()).map(|(image, _)| image)
    }

    fn trim(&mut self, playing: &str, queue: &[crate::Playback], cx: &mut App) {
        while let Some(image) = self.evict(playing, queue) {
            // During layout GPUI temporarily takes the window out of App.
            cx.defer(move |cx| cx.drop_image(image, None));
        }
    }
}

pub(crate) fn placeholder(side: f32) -> Div {
    crate::row()
        .size_full()
        .justify_center()
        .bg(rgb(crate::PANEL))
        .child(crate::icon(
            crate::MUSIC,
            (side * 0.4).min(48.),
            crate::MUTED,
            false,
        ))
}

pub(crate) fn key(url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(url).ok()?;
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port().is_some()
        || parsed.fragment().is_some()
        || parsed.path() == "/"
        || parsed.as_str() != url
    {
        return None;
    }
    match parsed.host_str()? {
        "i.scdn.co" => {
            let id = parsed.path().strip_prefix("/image/")?;
            (id.len() == 40 && id.bytes().all(|b| b.is_ascii_hexdigit())).then(|| id.to_owned())
        }
        "mosaic.scdn.co"
        | "mosaic.spotifycdn.com"
        | "image-cdn-ak.spotifycdn.com"
        | "image-cdn.spotifycdn.com"
        | "blend-playlist-covers.spotifycdn.com"
        | "pickasso.spotifycdn.com"
        | "seed-mix-image.spotifycdn.com"
        | "wrapped-images.spotifycdn.com" => Some(format!("{:x}", Sha256::digest(url.as_bytes()))),
        _ => None,
    }
}

// For a 1–2× reduction each box contains at most four pixels. Repeating
// corners of one-pixel spans gives the same rounded mean as image::thumbnail.
fn square_thumbnail(rgb: &image::RgbImage) -> image::RgbaImage {
    debug_assert_eq!(rgb.width(), rgb.height());
    debug_assert!((257..=512).contains(&rgb.width()));
    let side = rgb.width() as usize;
    let offsets: [usize; 257] = std::array::from_fn(|i| (i * side).div_ceil(256));
    let input = rgb.as_raw().as_chunks::<3>().0;
    image::RgbaImage::from_fn(256, 256, |x, y| {
        let (x, y) = (x as usize, y as usize);
        let (left, right) = (offsets[x], offsets[x + 1] - 1);
        let (top, bottom) = (offsets[y] * side, (offsets[y + 1] - 1) * side);
        let channel = |k: usize| {
            let sample = |i: usize| input[i][k] as u16;
            ((sample(top + left)
                + sample(top + right)
                + sample(bottom + left)
                + sample(bottom + right)
                + 2)
                >> 2) as u8
        };
        image::Rgba([channel(0), channel(1), channel(2), 255])
    })
}

pub(crate) fn decode(bytes: &[u8], finish: Finish) -> Option<Arc<RenderImage>> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(2048);
    reader.limits(limits);
    let picture = reader.decode().ok()?;
    // Keep the 128-cell dither at 2x and fit four covers across GPUI's 1024px atlas.
    let mut pixels = match picture {
        image::DynamicImage::ImageRgb8(ref rgb)
            if rgb.width() == rgb.height() && (257..=512).contains(&rgb.width()) =>
        {
            square_thumbnail(rgb)
        }
        _ if picture.width() > 256 || picture.height() > 256 => {
            picture.thumbnail(256, 256).into_rgba8()
        }
        _ => picture.into_rgba8(),
    };
    if finish == Finish::Original {
        for p in pixels.as_flat_samples_mut().samples.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
        return Some(Arc::new(RenderImage::new([Frame::new(pixels)])));
    }
    // Two physical pixels per dot. Quantizing lightness as one channel
    // keeps the color registration intact at the edges of the print.
    for (y, row) in pixels.rows_mut().enumerate() {
        let thresholds = BAYER[(y / 2) & 3];
        for (x, p) in row.enumerate() {
            let [r, g, b, a] = p.0;
            let light = (77 * r as i32 + 150 * g as i32 + 29 * b as i32) >> 8;
            let threshold = thresholds[(x / 2) & 3] * 16 + 8;
            p.0 = if finish == Finish::Ink {
                let grey = ((light * 2 + threshold) >> 8) as u8 * 116 + 12;
                [grey, grey, grey, a]
            } else {
                let step = (light * 5 + threshold) >> 8;
                let delta = step * 51 - light;
                let shade = |c: u8| (c as i32 + delta).clamp(0, 255) as u8;
                [shade(b), shade(g), shade(r), a]
            };
        }
    }
    Some(Arc::new(RenderImage::new([Frame::new(pixels)])))
}

pub fn deck_dither() -> Arc<RenderImage> {
    static GRAIN: std::sync::OnceLock<Arc<RenderImage>> = std::sync::OnceLock::new();
    GRAIN
        .get_or_init(|| {
            let dots = image::RgbaImage::from_fn(368, 172, |x, y| {
                let density = (1. - x as f32 / 368.).powi(2);
                let threshold =
                    (BAYER[(y as usize / 4) % 4][(x as usize / 4) % 4] as f32 + 0.5) / 16.;
                let alpha = if threshold < density * 0.62 {
                    (26. * density) as u8
                } else {
                    0
                };
                image::Rgba([255, 255, 255, alpha])
            });
            Arc::new(RenderImage::new([Frame::new(dots)]))
        })
        .clone()
}

// Soloist has no PCM feed. Use the song's identity for the texture and lift
// peaks around timed vocal cues when available. Scrubbing only clips the atlas.
pub const COLUMNS: usize = 128;

pub fn accents(duration: u32, cues: impl Iterator<Item = u32>) -> [u8; COLUMNS] {
    let mut accents = [0u8; COLUMNS];
    for ms in cues.filter(|&ms| ms < duration) {
        let i = (ms as u64 * COLUMNS as u64 / duration as u64) as usize;
        accents[i] = (accents[i] + 1).min(3);
    }
    accents
}

pub fn waveform(uri: &str, accents: &[u8; COLUMNS]) -> Arc<RenderImage> {
    const WIDTH: usize = COLUMNS * 5;
    let seed = Sha256::digest(uri.as_bytes());
    let mut mask = [0u8; WIDTH * 45];
    for (i, &peak) in accents.iter().enumerate() {
        let x = i as f32;
        let noise = (seed[i % seed.len()] ^ seed[i / 4].rotate_left(3)) as f32 / 255.;
        let swell =
            (x * 0.16 + seed[0] as f32).sin() * 0.62 + (x * 0.37 + seed[1] as f32).cos() * 0.38;
        let envelope = 0.59 + 0.32 * swell + 0.26 * (peak as f32 * 0.45).min(1.);
        let height = (0.45 + 4.5 * envelope * (0.45 + noise * 0.75)).min(4.8);
        for j in 0usize..9 {
            let row = j.abs_diff(4);
            let threshold = (BAYER[row % 4][i % 4] as f32 + 0.5) / 16.;
            if row as f32 + threshold <= height {
                for y in j * 5..j * 5 + 4 {
                    let start = y * WIDTH + i * 5;
                    mask[start..start + 4].fill(255 - row as u8 * 19);
                }
            }
        }
    }
    let layer = |color: u32| {
        let [b, g, r, _] = color.to_le_bytes();
        let mut pixels = image::RgbaImage::new(WIDTH as u32, 45);
        for (p, &alpha) in pixels.pixels_mut().zip(&mask) {
            p.0 = [b, g, r, alpha];
        }
        Frame::new(pixels)
    };
    Arc::new(RenderImage::new(vec![
        layer(0x747981),
        layer(crate::ACCENT),
    ]))
}

fn cover_ink(cover: &RenderImage) -> Option<[u8; 3]> {
    let pixels = cover.as_bytes(0)?.as_chunks::<4>().0;
    // Find a bright, chromatic ink, falling back to silver on monochrome sleeves.
    let &[b, g, r, _] = pixels.iter().step_by(47).max_by_key(|&&[b, g, r, _]| {
        let chroma = r.max(g).max(b) - r.min(g).min(b);
        r as i32 + g as i32 + b as i32 + 5 * chroma as i32
    })?;
    Some([b, g, r].map(|v| (v as u16 * 3 / 4 + 52) as u8))
}

// Interpolate a short loop of low-resolution distortion maps instead of blurring every frame.
const FLOW: usize = 20;
fn blurred_cover(cover: &RenderImage) -> Option<Arc<RenderImage>> {
    let size = cover.size(0);
    let source = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(
        size.width.0 as u32,
        size.height.0 as u32,
        cover.as_bytes(0)?,
    )?;
    let source = image::imageops::thumbnail(&source, 24, 24);
    let mut small = image::imageops::blur(&source, 1.75);
    // Recover vivid details (often lettering) that disappear during the blur.
    let ink = cover_ink(cover)?.map(f32::from);
    let high = ink[0].max(ink[1]).max(ink[2]);
    let tint = ink.map(|v| (high - v) / high.max(1.));
    for pixel in small.pixels_mut() {
        let [b, g, r, _] = pixel.0.map(f32::from);
        let luma = 0.21 * r + 0.72 * g + 0.07 * b;
        let gain = 1.85 / (1. + luma * 0.008);
        let neutral = (1. - (r.max(g).max(b) - r.min(g).min(b)) / 65.).clamp(0., 1.);
        for (c, absorb) in pixel.0[..3].iter_mut().zip(tint) {
            let color = (luma + (*c as f32 - luma) * 3.1).max(0.);
            *c = (7. + gain * color * (1. - neutral * absorb)) as u8;
        }
        pixel.0[3] = 255;
    }
    let frames = (0..FLOW)
        .map(|i| {
            let t = i as f32 * std::f32::consts::TAU / FLOW as f32;
            let field = image::RgbaImage::from_fn(44, 30, |x, y| {
                let u = x as f32 / 43.;
                let v = y as f32 / 29.;
                let a = 0.18 * (t + 3.8 * v - 1.6 * u).sin() + 0.09 * (t * 2. - 5. * v).cos();
                let b = 0.21 * (t + 4.5 * u + 1.1 * v).cos() + 0.07 * (t * 2. + 5. * u).sin();
                let sx = (0.12 + 0.76 * u + a).clamp(0., 1.);
                let sy = (0.12 + 0.76 * v + b).clamp(0., 1.);
                image::imageops::interpolate_bilinear(&small, 23. * sx, 23. * sy).unwrap()
            });
            Frame::new(field)
        })
        .collect::<Vec<_>>();
    Some(Arc::new(RenderImage::new(frames)))
}

pub struct Backdrop {
    texture: Arc<RenderImage>,
    playing: bool,
    phase: f32,
    tick: Option<gpui::Task<()>>,
}

impl gpui::Render for Backdrop {
    fn render(&mut self, w: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui::{canvas, linear_color_stop, linear_gradient, rgba};
        // A hidden stage stops scheduling frames as soon as it leaves the render tree.
        if self.playing && w.is_window_active() && self.tick.is_none() {
            self.tick = Some(cx.spawn(async move |this, cx| {
                smol::Timer::after(Duration::from_millis(66)).await;
                let _ = this.update(cx, |bg, cx| {
                    bg.tick = None;
                    if bg.playing {
                        bg.phase = (bg.phase + 0.066) % FLOW as f32;
                        cx.notify();
                    }
                });
            }));
        }
        let frame = self.phase as usize;
        let layer = |index: usize| {
            let texture = self.texture.clone();
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let _ = window.paint_image(bounds, Default::default(), texture, index, false);
                },
            )
            .absolute()
            .inset_0()
            .size_full()
        };
        let narrow = f32::from(w.viewport_size().width) < 720.;
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .child(layer(frame))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .opacity(self.phase.fract())
                    .child(layer((frame + 1) % FLOW)),
            )
            .child(div().absolute().inset_0().bg(linear_gradient(
                100.,
                linear_color_stop(rgba(if narrow { 0x05050964 } else { 0x05050920 }), 0.),
                linear_color_stop(rgba(0x05050973), 0.84),
            )))
            .child(div().absolute().inset_0().bg(linear_gradient(
                180.,
                linear_color_stop(rgba(0x08080c00), 0.51),
                linear_color_stop(rgba(0x08080c72), 1.),
            )))
    }
}

struct Cache {
    client: reqwest::Client,
    dir: PathBuf,
    locks: Mutex<HashMap<String, Arc<smol::lock::Mutex<()>>>>,
}

enum Loaded {
    Disk,
    Image(Arc<RenderImage>),
}

impl Cache {
    fn new() -> Self {
        Self {
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(8))
                .build()
                .expect("HTTPS client"),
            dir: crate::spotify::cache_dir().join("Covers"),
            locks: Mutex::default(),
        }
    }

    // A visible request can join the same cover's prefetch without waiting for the rest.
    async fn get(&self, url: &str, id: &str, finish: Option<Finish>) -> Option<Loaded> {
        let lock = self
            .locks
            .lock()
            .unwrap()
            .entry(id.to_owned())
            .or_default()
            .clone();
        let _guard = lock.lock().await;
        let result = self.load(url, self.dir.join(id), finish).await;
        let mut locks = self.locks.lock().unwrap();
        if Arc::strong_count(&lock) == 2 {
            locks.remove(id);
        }
        result
    }

    async fn load(&self, url: &str, file: PathBuf, finish: Option<Finish>) -> Option<Loaded> {
        let cached = file.clone();
        if let Ok(Some(hit)) = tokio::task::spawn_blocking(move || {
            let size = std::fs::metadata(&cached).ok()?.len();
            if !(1..=MAX_BYTES as u64).contains(&size) {
                return None;
            }
            let Some(finish) = finish else {
                return Some(Loaded::Disk);
            };
            decode(&std::fs::read(cached).ok()?, finish).map(Loaded::Image)
        })
        .await
        {
            return Some(hit);
        }
        let mut response = self
            .client
            .get(url)
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if bytes.len() + chunk.len() > MAX_BYTES {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        tokio::task::spawn_blocking(move || {
            if let Some(finish) = finish {
                let image = decode(&bytes, finish)?;
                let _ = save(&file, &bytes);
                Some(Loaded::Image(image))
            } else {
                let (w, h) = ImageReader::new(Cursor::new(&bytes))
                    .with_guessed_format()
                    .ok()?
                    .into_dimensions()
                    .ok()?;
                if !(1..=2048).contains(&w) || !(1..=2048).contains(&h) {
                    return None;
                }
                save(&file, &bytes).ok()?;
                Some(Loaded::Disk)
            }
        })
        .await
        .ok()?
    }

    async fn warm<'a>(
        &self,
        mut urls: impl Iterator<Item = &'a str>,
        seen: &mut HashSet<String>,
    ) -> (usize, usize) {
        let mut requests = stream::FuturesUnordered::new();
        let mut saved = 0;
        let mut failed = Vec::new();
        loop {
            while requests.len() < 4
                && let Some(url) = urls.next()
            {
                if !seen.contains(url)
                    && let Some(id) = key(url)
                {
                    seen.insert(url.to_owned());
                    requests.push(async move { (url, self.get(url, &id, None).await.is_some()) });
                }
            }
            let Some((url, ok)) = requests.next().await else {
                break;
            };
            if ok {
                saved += 1;
            } else {
                failed.push(url);
            }
        }
        for &url in &failed {
            seen.remove(url);
        }
        (saved, failed.len())
    }
}

fn save(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(file.parent().unwrap())?;
    let temp = file.with_extension(std::process::id().to_string());
    let result = std::fs::write(&temp, bytes).and_then(|_| std::fs::rename(&temp, file));
    if result.is_err() {
        let _ = std::fs::remove_file(temp);
    }
    result
}

#[cfg(test)]
pub async fn warm_disk<'a>(urls: impl Iterator<Item = &'a str>) -> (usize, usize) {
    Cache::new().warm(urls, &mut HashSet::new()).await
}

// Inline tracks take up slots but don't need separate covers.
fn cover_position(row: usize, expanded: Option<(usize, usize)>) -> usize {
    match expanded {
        Some((at, tracks)) => row - row.saturating_sub(at + 1).min(tracks),
        None => row,
    }
}

impl Player {
    pub fn prefetch_library(&mut self, library: Arc<Library>) {
        let art = &mut self.artwork;
        if art.prefetch.is_none() {
            let (sender, rx) = smol::channel::bounded::<Arc<Library>>(1);
            let cache = art.cache.clone();
            let task = self.runtime.spawn(async move {
                let mut seen = HashSet::new();
                while let Ok(batch) = rx.recv().await {
                    let dir = crate::spotify::directory();
                    let ((_, failed), _) = tokio::join!(
                        cache.warm(batch.covers(), &mut seen),
                        crate::library::warm_albums(&dir, &batch),
                    );
                    if failed > 0 && rx.is_empty() {
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        cache.warm(batch.covers(), &mut seen).await;
                    }
                }
            });
            art.prefetch = Some(Preload { sender, task });
        }
        // Each refresh supplies the complete library, so only keep the latest waiting snapshot.
        let _ = art.prefetch.as_ref().unwrap().sender.force_send(library);
    }

    pub fn prefetch_queue(&mut self, cx: &mut Context<Self>) {
        self.warm_next(cx);
        let cache = self.artwork.cache.clone();
        if self.queue.len() <= crate::QUEUE_LOOKAHEAD {
            return;
        }
        let urls: Vec<_> = self
            .queue
            .iter()
            .skip(crate::QUEUE_LOOKAHEAD)
            .map(|t| t.cover.clone())
            .collect();
        self.runtime.spawn(async move {
            cache
                .warm(urls.iter().map(String::as_str), &mut HashSet::new())
                .await;
        });
    }

    pub fn warm_nearby(
        &mut self,
        rows: std::ops::Range<usize>,
        cols: usize,
        cx: &mut Context<Self>,
    ) {
        if !self.searching() && self.tab == Tab::Albums && self.page_detail().is_some() {
            return;
        }
        let viewport = (rows.clone(), cols);
        if self.artwork.viewport.as_ref() == Some(&viewport) {
            return;
        }
        self.artwork.viewport = Some(viewport);
        let ahead = cols.max(4);
        let start = cover_position(rows.start, self.expanded()) * cols;
        let end = cover_position(rows.end, self.expanded()) * cols;
        let len = self.visible.len();
        // Keep draining the current viewport even between paints. A scroll
        // replaces any queued work before it can delay the newly visible rows.
        let indices =
            (start..(end + ahead * 2).min(len)).chain(start.saturating_sub(ahead)..start.min(len));
        // Keep at most the six in-flight downloads. Only repaint for the new viewport.
        let mut pending = std::mem::take(&mut self.artwork.pending);
        if self.saves.picker.is_none() {
            pending.values_mut().for_each(|visible| *visible = false);
        }
        let songs = self.is_songs();
        let covers = indices
            .filter_map(|i| {
                let index = self.visible[i];
                let cover = if self.showing_queue() {
                    &self.queue[index].cover
                } else if songs {
                    &self.song(self.track_uri(index)?)?.cover
                } else {
                    &self.collection()[index].cover
                };
                let visible = i < end && i >= start;
                if let Some(requested) = pending.get_mut(cover) {
                    *requested |= visible;
                    return None;
                }
                (!cover.is_empty() && !self.artwork.images.contains_key(cover))
                    .then(|| (cover.clone(), visible))
            })
            .collect();
        self.artwork.pending = pending;
        self.artwork.warm = covers;
        self.artwork.capacity =
            (rows.len() * cols + cols + 3 * ahead + crate::QUEUE_LOOKAHEAD + 2).max(WARM);
        self.artwork.trim(&self.playback.cover, &self.queue, cx);
        self.warm_next(cx);
    }

    fn warm_next(&mut self, cx: &mut Context<Self>) {
        let deck = &self.playback.cover;
        if self.artwork.pending.len() < 6 && self.artwork.needs_fetch(deck) {
            self.fetch_art(deck.clone(), true, cx);
        }
        // A fast switch can leave all slots occupied by the previous page.
        if self.artwork.pending.len() < 6
            && let Some(detail) = self.page_detail()
            && self.artwork.needs_fetch(&detail.record.cover)
        {
            self.fetch_art(detail.record.cover.clone(), true, cx);
        }
        while let Some((_, visible)) = self.artwork.warm.front() {
            if self.artwork.pending.len() >= if *visible { 6 } else { 2 } {
                break;
            }
            let (url, visible) = self.artwork.warm.pop_front().unwrap();
            if self.artwork.needs_fetch(&url) {
                self.fetch_art(url, visible, cx);
            }
        }
        // Keep the next covers ready for the deck, even when the library isn't mounted.
        while self.artwork.pending.len() < 2 {
            let Some(next) = self
                .queue
                .iter()
                .take(crate::QUEUE_LOOKAHEAD)
                .map(|t| &t.cover)
                .find(|url| self.artwork.needs_fetch(url))
            else {
                break;
            };
            self.fetch_art(next.clone(), false, cx);
        }
    }

    fn fetch_art(&mut self, url: String, visible: bool, cx: &mut Context<Self>) {
        let cache = self.artwork.cache.clone();
        self.artwork.pending.insert(url.clone(), visible);
        let source = url.clone();
        let finish = self.prefs.finish;
        let generation = self.artwork.generation;
        let job = self
            .runtime
            .spawn(async move { cache.get(&source, &key(&source)?, Some(finish)).await });
        cx.spawn(async move |this, cx| {
            let result = job.await.ok().flatten();
            let _ = this.update(cx, |this, cx| {
                // The record header is visible independently of the virtualized track rows.
                let header = this.page_detail().is_some_and(|d| d.record.cover == url);
                let art = &mut this.artwork;
                if art.generation != generation {
                    return;
                }
                let visible = art.pending.remove(&url).unwrap_or_default();
                let deck = this.playback.cover == url;
                let picker = this.saves.picker.is_some();
                // The picker refreshes the library on close. Repaint sooner if an atlas tile may be evicted.
                let repaint = !picker || art.images.len() >= art.capacity;
                if let Some(Loaded::Image(image)) = result {
                    art.insert(url, image);
                    art.trim(&this.playback.cover, &this.queue, cx);
                } else {
                    art.failed.insert(url);
                }
                if deck || visible && picker {
                    cx.notify();
                }
                if (visible || header) && repaint && this.lyrics.is_none() {
                    App::notify(cx, this.browser.entity_id());
                }
                this.warm_next(cx);
            });
        })
        .detach();
    }

    pub fn art(&mut self, url: &str, side: f32, cx: &mut Context<Self>) -> Div {
        let tile = div()
            .size(px(side))
            .flex_none()
            .rounded(px(5.))
            .bg(rgb(crate::PANEL))
            .overflow_hidden();
        let art = &mut self.artwork;
        if let Some((picture, accessed)) = art.images.get_mut(url) {
            art.access += 1;
            *accessed = art.access;
            return tile.child(img(picture.clone()).size_full().rounded(px(5.)));
        }
        if url.is_empty() || art.failed.contains(url) {
            return tile.child(placeholder(side));
        }
        if let Some(visible) = art.pending.get_mut(url) {
            *visible = true;
        } else if art.pending.len() < 6 {
            self.fetch_art(url.to_owned(), true, cx);
        }
        tile
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn waveform_preserves_the_track_and_places_cues_at_their_time() {
        let quiet = waveform("a", &accents(128_000, std::iter::empty()));
        let timed = waveform("a", &accents(128_000, (64..128).map(|i| i * 1000)));
        let pixels = |image: &RenderImage, layer| {
            image
                .as_bytes(layer)
                .unwrap()
                .iter()
                .skip(3)
                .step_by(4)
                .copied()
                .collect::<Vec<_>>()
        };
        let base = pixels(&quiet, 0);
        let peaks = pixels(&timed, 0);
        assert_eq!(peaks, pixels(&timed, 1));
        assert!(peaks.iter().zip(&base).any(|(a, b)| a > b));
        let width = usize::from(timed.size(0).width);
        for (a, b) in peaks.chunks(width).zip(base.chunks(width)) {
            assert_eq!(&a[..width / 2], &b[..width / 2]);
        }
    }

    #[test]
    #[ignore = "Uses an already cached library for a release-mode scroll benchmark"]
    fn cached_cover_cost() {
        let library = Library::cached(&crate::spotify::directory()).unwrap();
        let dir = Cache::new().dir;
        let bytes: Vec<_> = library
            .albums
            .iter()
            .filter_map(|a| std::fs::read(dir.join(key(&a.cover)?)).ok())
            .take(200)
            .collect();
        assert!(!bytes.is_empty());
        let sample = |name: &str, render: &mut dyn FnMut(usize) -> Arc<RenderImage>| {
            let mut times = Vec::with_capacity(bytes.len());
            for i in 0..bytes.len() {
                let start = std::time::Instant::now();
                let result = std::hint::black_box(render(i));
                times.push(start.elapsed());
                assert!(!result.as_bytes(0).unwrap().is_empty());
            }
            times.sort_unstable();
            eprintln!(
                "{} {name}, median {:?}, p95 {:?}",
                times.len(),
                times[times.len() / 2],
                times[times.len() * 95 / 100]
            );
        };
        let art = decode(&bytes[0], Finish::Color).unwrap();
        let cues = accents(180_000, (0..650).map(|i| i * 273));
        for _ in 0..3 {
            sample("color covers", &mut |i| {
                decode(&bytes[i], Finish::Color).unwrap()
            });
            sample("original covers", &mut |i| {
                decode(&bytes[i], Finish::Original).unwrap()
            });
            sample("waveforms", &mut |i| {
                waveform(&library.albums[i].uri, &cues)
            });
            sample("backdrops", &mut |_| blurred_cover(&art).unwrap());
        }
    }

    #[test]
    fn cover_resize_matches_the_reference_box_filter() {
        for size in [257, 300, 301, 511, 512] {
            let rgb = image::RgbImage::from_fn(size, size, |x, y| {
                image::Rgb([
                    (x * y) as u8,
                    (y * 2 + 3 * x) as u8,
                    (23 * y + 11 * x) as u8,
                ])
            });
            let output = square_thumbnail(&rgb);
            let reference = image::DynamicImage::ImageRgb8(rgb)
                .thumbnail(256, 256)
                .into_rgba8();
            assert!(output == reference, "cover size {size}");
        }
    }

    #[test]
    fn peak_buckets_ignore_out_of_range_cues_and_stop_when_saturated() {
        assert_eq!(accents(0, [0].into_iter()), [0; COLUMNS]);
        let some = accents(1280, [5, 6, 7, 8, 1279, 1280].into_iter());
        assert_eq!(some[0], 3);
        assert_eq!(some[127], 1);
        assert_eq!(some, accents(1280, [0, 1, 2, 1270].into_iter()));
    }

    #[test]
    fn rejects_foreign_or_traversing_art() {
        assert!(key("https://i.scdn.co/image/ab67616d0000e1a394b498cee911326c62511995").is_some());
        assert!(key("https://i.scdn.co/image/../../Library").is_none());
        assert!(key("https://mosaic.scdn.co/a/../b").is_none());
        assert!(key("https://mosaic.scdn.co.evil.example/300/abcd").is_none());
        assert!(key("https://mosaic.scdn.co/300/abcd").is_some());
        assert!(
            key("https://not-spotify.com/image/ab67616d0000e1a394b498cee911326c62511995").is_none()
        );
        assert!(decode(b"not an image", Finish::Color).is_none());
    }

    #[test]
    fn a_pending_header_is_not_fetched_twice_or_retried_until_refresh() {
        let mut art = Artwork::new();
        let cover = "playlist";
        assert!(art.needs_fetch(cover));
        art.pending.insert(cover.into(), false);
        art.invalidate_viewport();
        assert!(!art.needs_fetch(cover));
        art.pending.remove(cover);
        art.failed.insert(cover.into());
        assert!(!art.needs_fetch(cover));
        art.retry();
        assert!(art.needs_fetch(cover));
    }

    #[test]
    fn album_header_color_follows_the_decoded_cover_even_after_refetch() {
        let mut art = Artwork::new();
        assert!(art.swatch("track").is_none());
        for bgra in [[12, 25, 170, 255], [210, 25, 12, 255]] {
            let data = image::RgbaImage::from_pixel(2, 2, image::Rgba(bgra));
            art.insert(
                "track".into(),
                Arc::new(RenderImage::new([Frame::new(data)])),
            );
            assert!(!art.needs_fetch("track"));
            let backdrop = blurred_cover(&art.images["track"].0).unwrap();
            assert!(backdrop.as_bytes(0).unwrap().len() <= 120_000);
            let color = art.swatch("track").unwrap();
            assert_eq!(color.r > color.b, bgra[2] > bgra[0]);
        }
    }

    #[test]
    fn scrolling_past_disclosure_warms_the_next_album_and_protects_the_deck() {
        let expanded = Some((2, 7));
        assert_eq!(cover_position(2, expanded), 2);
        assert_eq!(cover_position(5, expanded), 3);
        assert_eq!(cover_position(10, expanded), 3);
        assert_eq!(cover_position(12, expanded), 5);
        let mut art = Artwork::new();
        art.capacity = 3;
        let next = crate::Playback {
            cover: "next".to_owned(),
            ..Default::default()
        };
        for key in ["playing", "next", "scrolled away", "visible"] {
            art.insert(key.into(), deck_dither());
        }
        assert!(art.evict("playing", &[next]).is_some());
        assert!(!art.images.contains_key("scrolled away"));
        assert!(art.evict("playing", &[]).is_none());
    }

    #[test]
    fn ordered_shading_preserves_color_and_alpha() {
        let sample = image::RgbaImage::from_pixel(8, 8, image::Rgba([80, 120, 176, 200]));
        let mut png = Cursor::new(Vec::new());
        sample.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let original = decode(png.get_ref(), Finish::Original).unwrap();
        assert!(
            original
                .as_bytes(0)
                .unwrap()
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [176, 120, 80, 200])
        );
        let image = decode(png.get_ref(), Finish::Color).unwrap();
        assert!(image.size(0).width.0 <= 256);
        let pixels = image.as_bytes(0).unwrap();
        assert!(pixels.as_chunks::<4>().0.iter().any(|p| p[0] != pixels[0]));
        for p in pixels.as_chunks::<4>().0 {
            assert_eq!(p[3], 200);
            assert_eq!(p[0] - p[1], 56);
            assert_eq!(p[1] - p[2], 40);
        }
        let avg = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| i32::from(p[1]))
            .sum::<i32>()
            / 64;
        assert!((avg - 120).abs() < 3);
        let ink = decode(png.get_ref(), Finish::Ink).unwrap();
        assert!(
            ink.as_bytes(0)
                .unwrap()
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[0] == p[1] && p[1] == p[2] && p[3] == 200)
        );
        let raw = decode(png.get_ref(), Finish::Original).unwrap();
        assert_eq!(&raw.as_bytes(0).unwrap()[..4], &[176, 120, 80, 200]);
        let wash = blurred_cover(&raw).unwrap();
        let pixels = wash.as_bytes(0).unwrap().as_chunks::<4>().0;
        assert!(
            pixels
                .iter()
                .all(|[b, g, r, a]| b > g && g > r && *a == 255)
        );
    }

    #[test]
    fn backdrop_preserves_both_sides_of_the_cover() {
        let cover = image::RgbaImage::from_fn(64, 64, |x, _| {
            image::Rgba(if x < 32 {
                [0, 0, 220, 255]
            } else {
                [200, 0, 0, 255]
            })
        });
        let wash = blurred_cover(&RenderImage::new([Frame::new(cover)])).unwrap();
        let pixels = wash.as_bytes(0).unwrap().as_chunks::<4>().0;
        assert!(pixels[0][2] > pixels[0][0]);
        assert!(pixels[43][0] > pixels[43][2]);
        assert!(pixels.iter().any(|p| p[0] > 50 && p[2] > 50));
        assert_ne!(wash.as_bytes(0), wash.as_bytes(FLOW / 2));
        assert!(wash.as_bytes(0).unwrap().len() * FLOW <= 120_000);
    }
}
