#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bridge;
mod desktop;
mod discord;
mod images;
mod media;
mod persistence;
mod scrobble;
mod settings;
mod ui;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use spite_visuals::backdrop;

fn extract_hwnd(cc: &eframe::CreationContext<'_>) -> Option<*mut std::ffi::c_void> {
    let handle = cc.window_handle().ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(win32) => Some(win32.hwnd.get() as *mut std::ffi::c_void),
        _ => None,
    }
}

fn main() -> eframe::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let data_dir = settings::data_dir();
    let app_settings = settings::load(&data_dir);
    let presets = spite_visuals::preset::load_all_presets(&data_dir.join("themes"));
    let active_preset = spite_visuals::preset::find_preset(&presets, &app_settings.theme_id);
    let allow_translucent =
        app_settings.renderer == settings::RendererMode::OpenGl && active_preset.supports_mica;
    let translucent = backdrop::init(app_settings.backdrop, allow_translucent);

    let mut wgpu_setup = eframe::egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    wgpu_setup.instance_descriptor.backends = wgpu::Backends::DX12 | wgpu::Backends::VULKAN;
    let default_device_desc = wgpu_setup.device_descriptor.clone();
    wgpu_setup.device_descriptor = std::sync::Arc::new(move |adapter| wgpu::DeviceDescriptor {
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        ..default_device_desc(adapter)
    });
    let wgpu_options = eframe::egui_wgpu::WgpuConfiguration {
        surface: eframe::egui_wgpu::SurfaceConfig::LOW_LATENCY,
        wgpu_setup: eframe::egui_wgpu::WgpuSetup::CreateNew(wgpu_setup),
        ..Default::default()
    };

    let native_options = eframe::NativeOptions {
        renderer: match app_settings.renderer {
            settings::RendererMode::Wgpu => eframe::Renderer::Wgpu,
            settings::RendererMode::OpenGl => eframe::Renderer::Glow,
        },
        wgpu_options,
        viewport: egui::ViewportBuilder::default()
            .with_title("spite-fy")
            .with_decorations(false)
            .with_transparent(translucent)
            .with_inner_size([1240.0, 820.0])
            .with_min_inner_size([860.0, 560.0]),
        ..Default::default()
    };

    eframe::run_native(
        "spite-fy",
        native_options,
        Box::new(move |cc| {
            let hwnd = extract_hwnd(cc);
            if let Some(hwnd_ptr) = hwnd {
                backdrop::attach(hwnd_ptr, app_settings.dark_mode);
            }
            let app = ui::SpiteApp::new(cc, hwnd, data_dir, app_settings)
                .map_err(|err| -> Box<dyn std::error::Error + Send + Sync> { err.into() })?;
            Ok(Box::new(app))
        }),
    )
}
