use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use tokio::runtime::Handle;

const MAX_CACHED_TEXTURES: usize = 256;

/// Non-blocking remote album/artist image loader & GPU texture cache.
pub struct CoverCache {
    http: reqwest::Client,
    rt: Handle,
    tx: Sender<(String, Result<egui::ColorImage, ()>)>,
    rx: Receiver<(String, Result<egui::ColorImage, ()>)>,
    pending: HashSet<String>,
    failed: HashSet<String>,
    textures: HashMap<String, egui::TextureHandle>,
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
            tx,
            rx,
            pending: HashSet::new(),
            failed: HashSet::new(),
            textures: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    pub fn drain(&mut self, ctx: &egui::Context) {
        while let Ok((url, result)) = self.rx.try_recv() {
            self.pending.remove(&url);
            match result {
                Ok(img) => {
                    let handle = ctx.load_texture(
                        format!("cover:{url}"),
                        img,
                        egui::TextureOptions::LINEAR,
                    );
                    if !self.textures.contains_key(&url) {
                        self.order.push_back(url.clone());
                    }
                    self.textures.insert(url, handle);
                    while self.textures.len() > MAX_CACHED_TEXTURES {
                        if let Some(oldest) = self.order.pop_front() {
                            self.textures.remove(&oldest);
                        } else {
                            break;
                        }
                    }
                }
                Err(()) => {
                    self.failed.insert(url);
                }
            }
        }
    }

    pub fn get(&mut self, ctx: &egui::Context, url: &str) -> Option<&egui::TextureHandle> {
        let trimmed = url.trim();
        if trimmed.is_empty() || self.failed.contains(trimmed) {
            return None;
        }
        if self.textures.contains_key(trimmed) {
            return self.textures.get(trimmed);
        }
        if self.pending.contains(trimmed) {
            return None;
        }

        let key = trimmed.to_owned();
        self.pending.insert(key.clone());
        let http = self.http.clone();
        let tx = self.tx.clone();
        let ctx_clone = ctx.clone();

        self.rt.spawn(async move {
            let decoded = fetch_and_decode(&http, &key).await;
            let _ = tx.send((key, decoded));
            ctx_clone.request_repaint();
        });

        None
    }
}

async fn fetch_and_decode(http: &reqwest::Client, url: &str) -> Result<egui::ColorImage, ()> {
    let resp = http.get(url).send().await.map_err(|_| ())?;
    if !resp.status().is_success() {
        return Err(());
    }
    let bytes = resp.bytes().await.map_err(|_| ())?;
    tokio::task::spawn_blocking(move || decode_color_image(&bytes))
        .await
        .map_err(|_| ())?
}

fn decode_color_image(bytes: &[u8]) -> Result<egui::ColorImage, ()> {
    let img = image::load_from_memory(bytes).map_err(|_| ())?;
    let thumb = if img.width() > 384 || img.height() > 384 {
        img.thumbnail(384, 384)
    } else {
        img
    };
    let rgba = thumb.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Ok(egui::ColorImage::from_rgba_unmultiplied(
        size,
        rgba.as_raw(),
    ))
}
