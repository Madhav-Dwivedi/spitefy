use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use tokio::runtime::Handle;
use tokio::sync::Semaphore;

use crate::art::{self, ProcessedArt};

const MAX_CACHED_TEXTURES: usize = 256;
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
    pending: HashSet<String>,
    failed: HashMap<String, Instant>,
    textures: HashMap<String, egui::TextureHandle>,
    static_textures: HashMap<String, egui::TextureHandle>,
    processed: HashMap<String, ProcessedArt>,
    order: VecDeque<String>,
}

impl CoverCache {
    pub fn new(rt: Handle) -> Self {
        let (tx, rx) = mpsc::channel();
        let http = reqwest::Client::builder()
            .user_agent("spite-fy/0.2.0")
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            http,
            rt,
            sem: Arc::new(Semaphore::new(MAX_CONCURRENT_FETCHES)),
            tx,
            rx,
            pending: HashSet::new(),
            failed: HashMap::new(),
            textures: HashMap::new(),
            static_textures: HashMap::new(),
            processed: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    pub fn drain(&mut self, ctx: &egui::Context) {
        let mut uploaded = 0usize;
        while uploaded < MAX_UPLOADS_PER_FRAME
            && let Ok((url, result)) = self.rx.try_recv()
        {
            self.pending.remove(&url);
            match result {
                Ok(decoded) => {
                    uploaded += 1;
                    self.failed.remove(&url);
                    let handle = ctx.load_texture(
                        format!("cover:{url}"),
                        decoded.image,
                        egui::TextureOptions::LINEAR,
                    );
                    if !self.textures.contains_key(&url) {
                        self.order.push_back(url.clone());
                    }
                    self.textures.insert(url.clone(), handle);
                    self.processed.insert(url, decoded.processed);
                    while self.textures.len() > MAX_CACHED_TEXTURES {
                        if let Some(oldest) = self.order.pop_front() {
                            self.textures.remove(&oldest);
                            self.processed.remove(&oldest);
                        } else {
                            break;
                        }
                    }
                }
                Err(()) => {
                    self.failed.insert(url, Instant::now());
                }
            }
        }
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
        bytes: &[u8],
    ) -> Option<&egui::TextureHandle> {
        if self.static_textures.contains_key(key) {
            return self.static_textures.get(key);
        }
        if self.is_recently_failed(key) {
            return None;
        }
        if let Ok(img) = image::load_from_memory(bytes) {
            let thumb = if img.width() > 384 || img.height() > 384 {
                img.thumbnail(384, 384)
            } else {
                img
            };
            let rgba = thumb.to_rgba8();
            let (w, h) = (rgba.width(), rgba.height());
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [w as usize, h as usize],
                rgba.as_raw(),
            );
            let handle = ctx.load_texture(key, image, egui::TextureOptions::LINEAR);
            self.static_textures.insert(key.to_owned(), handle);
            self.static_textures.get(key)
        } else {
            self.failed.insert(key.to_owned(), Instant::now());
            None
        }
    }

    pub fn ensure_processed(&mut self, ctx: &egui::Context, url: &str) -> Option<&ProcessedArt> {
        let trimmed = url.trim();
        if trimmed.is_empty() {
            return None;
        }
        if self.processed.contains_key(trimmed) {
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
            return;
        }
        let key = trimmed.to_owned();
        self.pending.insert(key.clone());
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

async fn fetch_and_decode(http: &reqwest::Client, url: &str) -> Result<DecodedCover, ()> {
    let resp = http.get(url).send().await.map_err(|_| ())?;
    if !resp.status().is_success() {
        return Err(());
    }
    let bytes = resp.bytes().await.map_err(|_| ())?;
    tokio::task::spawn_blocking(move || decode_cover(&bytes))
        .await
        .map_err(|_| ())?
}

fn decode_cover(bytes: &[u8]) -> Result<DecodedCover, ()> {
    let img = image::load_from_memory(bytes).map_err(|_| ())?;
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
