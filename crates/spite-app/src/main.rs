#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod art;
mod bridge;
mod covers;
mod crash;
mod fonts;
mod keybindings;
mod preset;
mod renderer;
mod shader;
mod single_instance;
mod state;
mod theme;
mod views;
mod win_backdrop;
mod win_hotkeys;
#[cfg(windows)]
mod win_identity;
mod win_smtc;
mod win_startup;
#[cfg(windows)]
mod win_taskbar;
mod win_tray;

use std::cell::Cell;

static PENDING_RELAUNCH_EXE: parking_lot::Mutex<Option<std::path::PathBuf>> =
    parking_lot::Mutex::new(None);

pub(crate) fn request_relaunch_on_exit(exe: std::path::PathBuf) {
    *PENDING_RELAUNCH_EXE.lock() = Some(exe);
}

fn load_early_settings() -> (
    spite_store::AppSettings,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    match spite_store::AppPaths::discover() {
        Ok(paths) => {
            let settings = spite_store::AppSettings::load_or_default(&paths.settings_path);
            (settings, paths.settings_path, paths.logs_dir)
        }
        Err(e) => {
            log::error!("Cannot load early settings: {e}");
            (
                spite_store::AppSettings::default(),
                std::path::PathBuf::from("settings_v2.json"),
                std::env::temp_dir().join("spitefy-logs"),
            )
        }
    }
}

fn load_window_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../assets/spitefy-256.png");
    let img = image::load_from_memory(bytes).ok()?.into_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

fn main() -> eframe::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    #[cfg(windows)]
    {
        win_identity::identify_process();
        if std::env::args_os().nth(1).as_deref()
            == Some(std::ffi::OsStr::new("--register-media-shortcut"))
        {
            if let Err(err) = win_identity::register_shortcut() {
                log::error!("Cannot register Start menu shortcut: {err}");
                std::process::exit(1);
            }
            return Ok(());
        }
    }

    let mut instance_guard = match single_instance::acquire_or_forward() {
        single_instance::AcquireResult::Primary(guard) => Some(guard),
        single_instance::AcquireResult::SecondaryForwarded => {
            log::info!("forwarded launch to existing spitefy instance; exiting");
            return Ok(());
        }
        single_instance::AcquireResult::Bypassed => None,
    };
    let (early_settings, settings_path, logs_dir) = load_early_settings();
    crash::install_panic_hook(logs_dir.clone());
    let initial_uri = single_instance::extract_spotify_uri_arg();

    let active_renderer = renderer::init(&early_settings.renderer);
    let backdrop_active = win_backdrop::init(&early_settings.window_backdrop, active_renderer);
    log::info!("starting spitefy: renderer={active_renderer:?}, backdrop_active={backdrop_active}");

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("spitefy")
        .with_app_id("spitefy")
        .with_decorations(!views::titlebar::custom())
        .with_inner_size([1240.0, 800.0])
        .with_min_inner_size([840.0, 560.0]);
    if let Some(icon) = load_window_icon() {
        viewport = viewport.with_icon(icon);
    }
    let start_minimized = std::env::args().any(|a| a == "--minimized");
    if backdrop_active {
        viewport = viewport.with_transparent(true);
    }

    let native_options = eframe::NativeOptions {
        renderer: match active_renderer {
            renderer::Renderer::OpenGl => eframe::Renderer::Glow,
            renderer::Renderer::Wgpu => eframe::Renderer::Wgpu,
        },
        viewport,
        multisampling: 0,
        depth_buffer: 0,
        stencil_buffer: 0,
        glow_options: eframe::egui_glow::GlowConfiguration::default(),
        wgpu_options: renderer::wgpu_options(),
        ..Default::default()
    };

    let started = Cell::new(false);
    let run = eframe::run_native(
        "spitefy",
        native_options,
        Box::new(|cc| {
            let gl_vendor = cc.gl.as_ref().map(|gl| {
                use eframe::glow::HasContext;
                unsafe {
                    let vendor = gl.get_parameter_string(eframe::glow::VENDOR);
                    let r = gl.get_parameter_string(eframe::glow::RENDERER);
                    let version = gl.get_parameter_string(eframe::glow::VERSION);
                    log::info!("gl: {r} ({version}, {vendor})");
                    vendor
                }
            });

            if let Some(rs) = &cc.wgpu_render_state {
                let info = rs.adapter.get_info();
                log::info!(
                    "wgpu: {} ({:?}, driver {} {})",
                    info.name,
                    info.backend,
                    info.driver,
                    info.driver_info
                );
            }

            let raw_hwnd = hwnd(cc);
            if let Some(h) = raw_hwnd {
                win_backdrop::prepare(h);
                views::titlebar::set_hwnd(h, gl_vendor.as_deref());
            }

            let bg = shader::Background::register(cc);
            let app = views::SpiteApp::new(cc, bg, raw_hwnd, initial_uri.clone())
                .map_err(|err| -> Box<dyn std::error::Error + Send + Sync> { err.into() })?;
            if start_minimized {
                cc.egui_ctx
                    .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }

            started.set(true);
            if let Ok(exe) = std::env::current_exe() {
                spite_core::updater::cleanup_old_binaries(&exe);
            }

            // If a `--renderer-retry` launch succeeded on the opposite renderer, persist it.
            if let Some(retry_r) = renderer::retry()
                && ((retry_r == renderer::Renderer::Wgpu && cc.wgpu_render_state.is_some())
                    || (retry_r == renderer::Renderer::OpenGl && cc.gl.is_some()))
            {
                let mut updated = spite_store::AppSettings::load_or_default(&settings_path);
                updated.renderer = match retry_r {
                    renderer::Renderer::Wgpu => "wgpu".to_owned(),
                    renderer::Renderer::OpenGl => "opengl".to_owned(),
                };
                let _ = updated.save_atomic(&settings_path);
            }

            Ok(Box::new(app))
        }),
    );

    let relaunch_on = |on: renderer::Renderer| -> bool {
        let args = renderer::retry_args(std::env::args_os().skip(1), on);
        std::env::current_exe()
            .and_then(|exe| std::process::Command::new(exe).args(&args).spawn())
            .is_ok()
    };

    drop(instance_guard.take());

    if let Some(relaunch_exe) = PENDING_RELAUNCH_EXE.lock().take() {
        log::info!(
            "relaunching updated spitefy binary: {}",
            relaunch_exe.display()
        );
        if let Err(e) = spite_core::updater::relaunch_update(&relaunch_exe) {
            log::error!("{e}");
        }
        return Ok(());
    }

    if let Err(ref error) = run {
        if !started.get() && renderer::retry().is_none() {
            match active_renderer {
                renderer::Renderer::OpenGl => {
                    log::warn!("OpenGL failed to start ({error}); retrying once with wgpu");
                    if relaunch_on(renderer::Renderer::Wgpu) {
                        return Ok(());
                    }
                }
                renderer::Renderer::Wgpu => {
                    log::warn!("wgpu failed to start ({error}); retrying once with OpenGL");
                    if relaunch_on(renderer::Renderer::OpenGl) {
                        return Ok(());
                    }
                }
            }
        }
        crash::log_fatal_error(&logs_dir, "eframe::run_native", error);
    }

    run
}

#[cfg(windows)]
fn hwnd(cc: &eframe::CreationContext<'_>) -> Option<*mut std::ffi::c_void> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match cc.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as *mut std::ffi::c_void),
        _ => None,
    }
}

#[cfg(not(windows))]
fn hwnd(_cc: &eframe::CreationContext<'_>) -> Option<*mut std::ffi::c_void> {
    None
}
