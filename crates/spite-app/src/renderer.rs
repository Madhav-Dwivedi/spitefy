//! Which GPU API draws the window. OpenGL unless the user picks wgpu (DX12 / Vulkan)
//! in Settings › Window, with automatic fallback if a driver fails to initialize.

use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Renderer {
    OpenGl,
    Wgpu,
}

static ACTIVE: OnceLock<Renderer> = OnceLock::new();

const RETRY_WGPU: &str = "--renderer-retry=wgpu";
const RETRY_OPENGL: &str = "--renderer-retry=opengl";
const RETRY_PREFIX: &str = "--renderer-retry";

pub fn retry() -> Option<Renderer> {
    retry_in(std::env::args_os().skip(1))
}

fn retry_in(mut args: impl Iterator<Item = std::ffi::OsString>) -> Option<Renderer> {
    args.find_map(|a| match a.to_str()? {
        RETRY_WGPU => Some(Renderer::Wgpu),
        RETRY_OPENGL => Some(Renderer::OpenGl),
        _ => None,
    })
}

pub fn retry_args(args: impl Iterator<Item = std::ffi::OsString>, on: Renderer) -> Vec<String> {
    let mut out: Vec<String> = args
        .filter_map(|a| a.into_string().ok())
        .filter(|a| !a.starts_with(RETRY_PREFIX))
        .collect();
    out.push(
        if on == Renderer::Wgpu {
            RETRY_WGPU
        } else {
            RETRY_OPENGL
        }
        .into(),
    );
    out
}

pub fn from_setting(val: &str) -> Renderer {
    match val.trim().to_ascii_lowercase().as_str() {
        "wgpu" => Renderer::Wgpu,
        _ => Renderer::OpenGl,
    }
}

pub fn init(saved_setting: &str) -> Renderer {
    let env_override = std::env::var("SPITE_RENDERER")
        .ok()
        .map(|s| from_setting(&s));
    let r = retry()
        .or(env_override)
        .unwrap_or_else(|| from_setting(saved_setting));
    let _ = ACTIVE.set(r);
    r
}

#[allow(dead_code)]
pub fn active() -> Renderer {
    *ACTIVE.get_or_init(|| Renderer::OpenGl)
}

pub fn backends() -> wgpu::Backends {
    #[cfg(windows)]
    {
        wgpu::Backends::DX12 | wgpu::Backends::VULKAN
    }
    #[cfg(target_os = "macos")]
    {
        wgpu::Backends::METAL
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        wgpu::Backends::VULKAN
    }
}

pub fn wgpu_options() -> eframe::egui_wgpu::WgpuConfiguration {
    let mut setup = eframe::egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    setup.instance_descriptor.backends = backends();
    let device = setup.device_descriptor.clone();
    setup.device_descriptor = std::sync::Arc::new(move |adapter| wgpu::DeviceDescriptor {
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        ..device(adapter)
    });
    eframe::egui_wgpu::WgpuConfiguration {
        surface: eframe::egui_wgpu::SurfaceConfig::LOW_LATENCY,
        wgpu_setup: eframe::egui_wgpu::WgpuSetup::CreateNew(setup),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn parses_retry_and_settings() {
        assert_eq!(from_setting("wgpu"), Renderer::Wgpu);
        assert_eq!(from_setting("opengl"), Renderer::OpenGl);
        assert_eq!(from_setting(""), Renderer::OpenGl);
        assert_eq!(
            retry_in([OsString::from("--renderer-retry=wgpu")].into_iter()),
            Some(Renderer::Wgpu)
        );
    }
}
