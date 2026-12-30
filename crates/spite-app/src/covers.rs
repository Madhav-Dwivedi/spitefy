use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use tokio::runtime::Handle;
use tokio::sync::Semaphore;

use crate::art::{self, ProcessedArt};

const MAX_CACHED_TEXTURES: usize = 256;
const MAX_PENDING_FETCHES: usize = 64;
const MAX_IMAGE_BYTES: usize = 12 * 1024 * 1024;
const MAX_IMAGE_DIM: u32 = 4096;
const MAX_IMAGE_ALLOC_BYTES: u64 = 64 * 1024 * 1024;
const MAX_UPLOADS_PER_FRAME: usize = 6;
const MAX_CONCURRENT_FETCHES: usize = 8;
const FAILED_RETRY_TTL: Duration = Duration::from_secs(60);

struct DecodedCover {
    image: egui::ColorImage,
    processed: ProcessedArt,
}

/// Non-blocking remote album/artist image loader, GPU texture cache, and processed backdrop cache.
pub struct CoverCache {
    http: reqwest::Client,
    rt: Handle,
    sem: Arc<Semaphore>,
    tx: Sender<(String, Result<DecodedCover, ()>)>,
    rx: Receiver<(String, Result<DecodedCover, ()>)>,
    static_tx: Sender<(String, Result<egui::ColorImage, ()>)>,
    static_rx: Receiver<(String, Result<egui::ColorImage, ()>)>,
    pending: HashSet<String>,
    pending_queue: Vec<String>,
    in_flight: usize,
    pending_static: HashSet<String>,
    failed: HashMap<String, Instant>,
    textures: HashMap<String, egui::TextureHandle>,
    static_textures: HashMap<String, egui::TextureHandle>,
    processed: HashMap<String, ProcessedArt>,
    last_used: HashMap<String, u64>,
    access_tick: u64,
}

impl CoverCache {
    #[allow(dead_code)]
    pub fn new(rt: Handle) -> Self {
        Self::new_with_proxy(rt, "system", "")
    }

    pub fn new_with_proxy(rt: Handle, proxy_mode: &str, proxy_url: &str) -> Self {
        let (tx, rx) = mpsc::channel();
        let (static_tx, static_rx) = mpsc::channel();
        let http = spite_api::build_http_client(
            reqwest::Client::builder()
                .user_agent("spitefy/0.2.0")
                .connect_timeout(Duration::from_secs(8))
                .timeout(Duration::from_secs(15)),
            proxy_mode,
            proxy_url,
        )
        .unwrap_or_else(|err| {
            log::warn!("CoverCache HTTP proxy configuration failed ({err}); failing closed");
            reqwest::Client::builder()
                .no_proxy()
                .proxy(
                    reqwest::Proxy::all("http://127.0.0.1:0")
                        .expect("static loopback fail-closed proxy"),
                )
                .build()
                .expect("fail-closed reqwest client")
        });
        Self {
            http,
            rt,
            sem: Arc::new(Semaphore::new(MAX_CONCURRENT_FETCHES)),
            tx,
            rx,
            static_tx,
            static_rx,
            pending: HashSet::new(),
            pending_queue: Vec::new(),
            in_flight: 0,
            pending_static: HashSet::new(),
            failed: HashMap::new(),
            textures: HashMap::new(),
            static_textures: HashMap::new(),
            processed: HashMap::new(),
            last_used: HashMap::new(),
            access_tick: 0,
        }
    }

    pub fn clear(&mut self) {
        self.textures.clear();
        self.static_textures.clear();
        self.processed.clear();
        self.last_used.clear();
        self.failed.clear();
        self.pending_queue.clear();
    }

    fn touch_lru(&mut self, key: &str) {
        self.access_tick = self.access_tick.wrapping_add(1);
        let tick = self.access_tick;
        if let Some(slot) = self.last_used.get_mut(key) {
            *slot = tick;
        } else {
            self.last_used.insert(key.to_owned(), tick);
        }
    }

    pub fn drain(&mut self, ctx: &egui::Context) {
        let mut uploaded = 0usize;
        while uploaded < MAX_UPLOADS_PER_FRAME
            && let Ok((url, result)) = self.rx.try_recv()
        {
            self.pending.remove(&url);
            self.in_flight = self.in_flight.saturating_sub(1);
            match result {
                Ok(decoded) => {
                    uploaded += 1;
                    self.failed.remove(&url);
                    let handle = ctx.load_texture(
                        format!("cover:{url}"),
                        decoded.image,
                        egui::TextureOptions::LINEAR,
                    );
                    self.touch_lru(&url);
                    self.textures.insert(url.clone(), handle);
                    self.processed.insert(url, decoded.processed);
                    while self.textures.len() > MAX_CACHED_TEXTURES {
                        let lru_key = self
                            .textures
                            .keys()
                            .min_by_key(|k| self.last_used.get(*k).copied().unwrap_or(0))
                            .cloned();
                        if let Some(oldest) = lru_key {
                            self.textures.remove(&oldest);
                            self.processed.remove(&oldest);
                            self.last_used.remove(&oldest);
                        } else {
                            break;
                        }
                    }
                }
                Err(()) => {
                    if self.failed.len() > 256 {
                        self.failed.retain(|_, at| at.elapsed() < FAILED_RETRY_TTL);
                    }
                    self.failed.insert(url, Instant::now());
                }
            }
        }
        while uploaded < MAX_UPLOADS_PER_FRAME
            && let Ok((key, result)) = self.static_rx.try_recv()
        {
            self.pending_static.remove(&key);
            match result {
                Ok(image) => {
                    uploaded += 1;
                    self.failed.remove(&key);
                    let handle = ctx.load_texture(key.clone(), image, egui::TextureOptions::LINEAR);
                    self.static_textures.insert(key, handle);
                }
                Err(()) => {
                    self.failed.insert(key, Instant::now());
                }
            }
        }
        self.pump_pending(ctx);
        if uploaded >= MAX_UPLOADS_PER_FRAME {
            ctx.request_repaint();
        }
    }

    fn is_recently_failed(&mut self, key: &str) -> bool {
        if let Some(at) = self.failed.get(key) {
            if at.elapsed() < FAILED_RETRY_TTL {
                return true;
            }
            self.failed.remove(key);
        }
        false
    }

    pub fn get(&mut self, ctx: &egui::Context, url: &str) -> Option<&egui::TextureHandle> {
        let trimmed = url.trim();
        if trimmed.is_empty() {
            return None;
        }
        if self.textures.contains_key(trimmed) {
            self.touch_lru(trimmed);
            return self.textures.get(trimmed);
        }
        if self.is_recently_failed(trimmed) {
            return None;
        }
        self.enqueue_fetch(ctx, trimmed);
        None
    }

    pub fn get_bytes(
        &mut self,
        ctx: &egui::Context,
        key: &str,
        bytes: &'static [u8],
    ) -> Option<&egui::TextureHandle> {
        if self.static_textures.contains_key(key) {
            return self.static_textures.get(key);
        }
        if self.is_recently_failed(key) {
            return None;
        }
        if !self.pending_static.contains(key) {
            let k = key.to_owned();
            self.pending_static.insert(k.clone());
            let sem = Arc::clone(&self.sem);
            let tx = self.static_tx.clone();
            let ctx_clone = ctx.clone();
            self.rt.spawn(async move {
                let _permit = sem.acquire_owned().await;
                let decoded = tokio::task::spawn_blocking(move || decode_static_cover(bytes))
                    .await
                    .map_err(|_| ())
                    .and_then(|r| r);
                let _ = tx.send((k, decoded));
                ctx_clone.request_repaint();
            });
        }
        None
    }

    pub fn ensure_processed(&mut self, ctx: &egui::Context, url: &str) -> Option<&ProcessedArt> {
        let trimmed = url.trim();
        if trimmed.is_empty() {
            return None;
        }
        if self.processed.contains_key(trimmed) {
            self.touch_lru(trimmed);
            return self.processed.get(trimmed);
        }
        if self.is_recently_failed(trimmed) {
            return None;
        }
        self.enqueue_fetch(ctx, trimmed);
        None
    }

    fn enqueue_fetch(&mut self, ctx: &egui::Context, trimmed: &str) {
        if self.pending.contains(trimmed) {
            // Boost priority to most-recent (LIFO) so visible covers load first after scrolling.
            if let Some(pos) = self.pending_queue.iter().position(|k| k == trimmed) {
                let item = self.pending_queue.remove(pos);
                self.pending_queue.push(item);
            }
            return;
        }
        // Evict oldest queued (unstarted) entry when at capacity so newly visible art wins.
        while self.pending_queue.len() >= MAX_PENDING_FETCHES {
            let evicted = self.pending_queue.remove(0);
            self.pending.remove(&evicted);
        }
        let key = trimmed.to_owned();
        self.pending.insert(key.clone());
        self.pending_queue.push(key);
        self.pump_pending(ctx);
    }

    fn pump_pending(&mut self, ctx: &egui::Context) {
        while self.in_flight < MAX_CONCURRENT_FETCHES
            && let Some(key) = self.pending_queue.pop()
        {
            self.in_flight += 1;
            let http = self.http.clone();
            let sem = Arc::clone(&self.sem);
            let tx = self.tx.clone();
            let ctx_clone = ctx.clone();

            self.rt.spawn(async move {
                let _permit = sem.acquire_owned().await;
                let decoded = fetch_and_decode(&http, &key).await;
                let _ = tx.send((key, decoded));
                ctx_clone.request_repaint();
            });
        }
    }
}

fn is_safe_local_art_path(path: &str) -> bool {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return false;
    }
    // Reject UNC network paths and extended-length device paths.
    if trimmed.starts_with(r"\\") || trimmed.starts_with("//") {
        return false;
    }
    let p = std::path::Path::new(trimmed);
    p.is_absolute()
        && p.components()
            .all(|c| !matches!(c, std::path::Component::ParentDir))
}

async fn read_capped_local_file(path: &str) -> Result<Vec<u8>, ()> {
    if !is_safe_local_art_path(path) {
        return Err(());
    }
    let meta = tokio::fs::metadata(path).await.map_err(|_| ())?;
    if !meta.is_file() || meta.len() as usize > MAX_IMAGE_BYTES {
        return Err(());
    }
    let bytes = tokio::fs::read(path).await.map_err(|_| ())?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(());
    }
    Ok(bytes)
}

async fn fetch_and_decode(http: &reqwest::Client, url: &str) -> Result<DecodedCover, ()> {
    let bytes = if let Some(local_path) = url.strip_prefix("local_art:") {
        read_capped_local_file(local_path).await?
    } else if url.starts_with("http://") || url.starts_with("https://") {
        let mut resp = http.get(url).send().await.map_err(|_| ())?;
        if !resp.status().is_success() {
            return Err(());
        }
        if resp
            .content_length()
            .is_some_and(|len| len as usize > MAX_IMAGE_BYTES)
        {
            return Err(());
        }
        let mut buf = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|_| ())? {
            if buf.len().saturating_add(chunk.len()) > MAX_IMAGE_BYTES {
                return Err(());
            }
            buf.extend_from_slice(&chunk);
        }
        buf
    } else {
        // Refuse arbitrary non-HTTP filesystem paths without the explicit `local_art:` prefix.
        return Err(());
    };
    tokio::task::spawn_blocking(move || decode_cover(&bytes))
        .await
        .map_err(|_| ())?
}

fn load_bounded_image(bytes: &[u8]) -> Result<image::DynamicImage, ()> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(());
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| ())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_DIM);
    limits.max_image_height = Some(MAX_IMAGE_DIM);
    limits.max_alloc = Some(MAX_IMAGE_ALLOC_BYTES);
    reader.limits(limits);
    reader.decode().map_err(|_| ())
}

fn decode_static_cover(bytes: &[u8]) -> Result<egui::ColorImage, ()> {
    let img = load_bounded_image(bytes)?;
    let thumb = if img.width() > 384 || img.height() > 384 {
        img.thumbnail(384, 384)
    } else {
        img
    };
    let rgba = thumb.to_rgba8();
    let w = rgba.width();
    let h = rgba.height();
    Ok(egui::ColorImage::from_rgba_unmultiplied(
        [w as usize, h as usize],
        rgba.as_raw(),
    ))
}

fn decode_cover(bytes: &[u8]) -> Result<DecodedCover, ()> {
    let img = load_bounded_image(bytes)?;
    let thumb = if img.width() > 384 || img.height() > 384 {
        img.thumbnail(384, 384)
    } else {
        img
    };
    let rgba = thumb.to_rgba8();
    let w = rgba.width();
    let h = rgba.height();
    let raw = rgba.as_raw();
    let processed = art::process_cover_rgba(w, h, raw);
    let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], raw);
    Ok(DecodedCover { image, processed })
}
