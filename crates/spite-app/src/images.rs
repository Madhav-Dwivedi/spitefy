use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, unbounded};
use egui::{ColorImage, Context, TextureHandle, TextureOptions};
use spite_visuals::art::{ProcessedArt, process_cover_rgba};
use tokio::runtime::Handle;

const MAX_TEXTURES: usize = 320;

enum ImageEntry {
    Loading,
    Ready {
        tex: TextureHandle,
        art: Option<ProcessedArt>,
    },
    Failed,
}

struct LoadedImage {
    url: String,
    with_art: bool,
    payload: Result<(ColorImage, Option<ProcessedArt>), String>,
}

/// Async cover-art downloader, bounded GPU texture cache, and active-track art processor.
pub struct CoverCache {
    http: reqwest::Client,
    runtime: Handle,
    egui_ctx: Context,
    entries: HashMap<String, ImageEntry>,
    order: VecDeque<String>,
    inflight: HashSet<String>,
    inflight_art: HashSet<String>,
    tx: Sender<LoadedImage>,
    rx: Receiver<LoadedImage>,
}

impl CoverCache {
    pub fn new(runtime: Handle, egui_ctx: Context) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(12))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let (tx, rx) = unbounded();
        Self {
            http,
            runtime,
            egui_ctx,
            entries: HashMap::new(),
            order: VecDeque::new(),
            inflight: HashSet::new(),
            inflight_art: HashSet::new(),
            tx,
            rx,
        }
    }

    pub fn poll(&mut self) {
        while let Ok(loaded) = self.rx.try_recv() {
            self.inflight.remove(&loaded.url);
            if loaded.with_art {
                self.inflight_art.remove(&loaded.url);
            }
            match loaded.payload {
                Ok((color_image, art)) => {
                    let tex = self.egui_ctx.load_texture(
                        format!("cover:{}", loaded.url),
                        color_image,
                        TextureOptions::LINEAR,
                    );
                    let existing_art = match self.entries.get(&loaded.url) {
                        Some(ImageEntry::Ready { art: Some(prev), .. }) => Some(prev.clone()),
                        _ => None,
                    };
                    self.entries.insert(
                        loaded.url.clone(),
                        ImageEntry::Ready {
                            tex,
                            art: art.or(existing_art),
                        },
                    );
                    self.order.push_back(loaded.url);
                    while self.order.len() > MAX_TEXTURES {
                        if let Some(oldest) = self.order.pop_front() {
                            self.entries.remove(&oldest);
                        }
                    }
                }
                Err(_) => {
                    if !matches!(self.entries.get(&loaded.url), Some(ImageEntry::Ready { .. })) {
                        self.entries.insert(loaded.url, ImageEntry::Failed);
                    }
                }
            }
        }
    }

    pub fn get(&mut self, url: &str) -> Option<&TextureHandle> {
        if url.is_empty() {
            return None;
        }
        if !self.entries.contains_key(url) && !self.inflight.contains(url) {
            self.request(url, false);
        }
        match self.entries.get(url) {
            Some(ImageEntry::Ready { tex, .. }) => Some(tex),
            _ => None,
        }
    }

    /// Returns the processed 64x64 blurred art + perceptual accent for the active track URL.
    pub fn get_processed_art(&mut self, url: &str) -> Option<&ProcessedArt> {
        if url.is_empty() {
            return None;
        }
        match self.entries.get(url) {
            Some(ImageEntry::Ready { art: Some(_), .. }) => {}
            Some(ImageEntry::Ready { art: None, .. }) | None => {
                if !self.inflight_art.contains(url) {
                    self.request(url, true);
                }
            }
            Some(ImageEntry::Loading) => {
                if !self.inflight_art.contains(url) && !self.inflight.contains(url) {
                    self.request(url, true);
                }
            }
            Some(ImageEntry::Failed) => return None,
        }
        match self.entries.get(url) {
            Some(ImageEntry::Ready { art: Some(art), .. }) => Some(art),
            _ => None,
        }
    }

    fn request(&mut self, url: &str, with_art: bool) {
        let url = url.to_owned();
        self.inflight.insert(url.clone());
        if with_art {
            self.inflight_art.insert(url.clone());
        }
        if !matches!(self.entries.get(&url), Some(ImageEntry::Ready { .. })) {
            self.entries.insert(url.clone(), ImageEntry::Loading);
        }
        let http = self.http.clone();
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let payload = fetch_and_decode(&http, &url, with_art).await;
            let _ = tx.send(LoadedImage {
                url,
                with_art,
                payload,
            });
            ctx.request_repaint();
        });
    }
}

async fn fetch_and_decode(
    http: &reqwest::Client,
    url: &str,
    with_art: bool,
) -> Result<(ColorImage, Option<ProcessedArt>), String> {
    let bytes: Vec<u8> = if let Some(path) = spite_engine::local_files::path_from_cover_url(url) {
        tokio::task::spawn_blocking(move || {
            spite_engine::local_files::extract_embedded_cover(&path)
                .ok_or_else(|| "no embedded cover art".to_owned())
        })
        .await
        .map_err(|e| format!("local cover task failed: {e}"))??
    } else {
        http.get(url)
            .send()
            .await
            .map_err(|e| format!("image fetch failed: {e}"))?
            .error_for_status()
            .map_err(|e| format!("image HTTP error: {e}"))?
            .bytes()
            .await
            .map_err(|e| format!("image read failed: {e}"))?
            .to_vec()
    };

    tokio::task::spawn_blocking(move || {
        let img = image::load_from_memory(&bytes)
            .map_err(|e| format!("image decode failed: {e}"))?;
        let rgba = img.to_rgba8();
        let w = rgba.width();
        let h = rgba.height();
        let raw = rgba.as_raw();
        let art = if with_art {
            Some(process_cover_rgba(w, h, raw))
        } else {
            None
        };
        let color_image = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], raw);
        Ok((color_image, art))
    })
    .await
    .map_err(|e| format!("image decode join failed: {e}"))?
}
