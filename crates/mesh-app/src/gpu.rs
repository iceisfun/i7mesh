use egui_wgpu::wgpu::{Adapter as WgpuAdapter, Backends, DeviceType, Instance};
use egui_wgpu::{RenderState, RendererOptions, WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
use std::sync::{Arc, OnceLock};
use thiserror::Error;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Adapter {
    /// Hardware for a window; software when headless, so that pictures do not depend on the GPU.
    #[default]
    Auto,
    Software,
    Hardware,
}

#[derive(Debug, Error)]
pub enum GpuError {
    #[error("no usable graphics adapter: {0}")]
    Create(String),
}

fn configure(setup: &mut WgpuSetupCreateNew, prefer: Adapter) {
    setup.instance_descriptor.backends.remove(Backends::BROWSER_WEBGPU);
    if prefer == Adapter::Auto {
        return;
    }
    setup.native_adapter_selector = Some(Arc::new(move |adapters: &[WgpuAdapter], surface| {
        let rank = |a: &&WgpuAdapter| {
            let kind = a.get_info().device_type;
            let hardware = match kind {
                DeviceType::DiscreteGpu => 0,
                DeviceType::IntegratedGpu => 1,
                DeviceType::Cpu => 3,
                _ => 2,
            };
            if prefer == Adapter::Software { usize::from(kind != DeviceType::Cpu) * 4 + hardware } else { hardware }
        };
        let fits = |a: &&WgpuAdapter| surface.is_none_or(|s| a.is_surface_supported(s));
        adapters.iter().filter(fits).min_by_key(rank).cloned().ok_or_else(|| "no adapter found".to_owned())
    }));
}

/// A device without a window.
pub fn headless_state(prefer: Adapter) -> Result<RenderState, GpuError> {
    let mut setup = WgpuSetupCreateNew::without_display_handle();
    configure(&mut setup, if prefer == Adapter::Auto { Adapter::Software } else { prefer });
    let setup = WgpuSetup::CreateNew(setup);
    // One instance stays for as long as the program runs. When the last one goes, the Vulkan loader unloads
    // the drivers, and one that is being made on another thread at that moment crashes. Tests do that.
    static KEPT: OnceLock<Instance> = OnceLock::new();
    KEPT.get_or_init(|| pollster::block_on(setup.new_instance()));
    let instance = pollster::block_on(setup.new_instance());
    let config = WgpuConfiguration { wgpu_setup: setup, ..WgpuConfiguration::default() };
    pollster::block_on(RenderState::create(&config, &instance, None, RendererOptions::PREDICTABLE))
        .map_err(|e| GpuError::Create(e.to_string()))
}

/// Applies the preference to the configuration eframe starts from.
pub fn window_setup(config: &mut WgpuConfiguration, prefer: Adapter) {
    if let WgpuSetup::CreateNew(setup) = &mut config.wgpu_setup {
        configure(setup, prefer);
    }
}

pub(crate) fn adapter_name(state: &RenderState) -> String {
    let i = state.adapter.get_info();
    format!("{} ({:?})", i.name, i.backend)
}
