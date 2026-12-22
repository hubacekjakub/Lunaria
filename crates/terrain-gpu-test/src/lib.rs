//! Headless `wgpu` parity harness verifying canonical `/shaders/*.wgsl` against `terrain-core`.

/// Canonical shared WGSL header embedded directly from the repository root.
pub const COMMON_WGSL: &str = include_str!("../../../shaders/common.wgsl");

#[cfg(test)]
mod tests {
    use super::COMMON_WGSL;

    #[test]
    fn common_wgsl_compiles_if_adapter_available() {
        assert!(COMMON_WGSL.contains("fn curvature_drop_m"));
        assert!(COMMON_WGSL.contains("struct TrackSample"));
        assert!(COMMON_WGSL.contains("struct GridHeader"));

        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            force_fallback_adapter: false,
            compatible_surface: None,
            ..Default::default()
        }));

        let Ok(adapter) = adapter else {
            eprintln!("No wgpu adapter available in this environment; skipping GPU shader compile.");
            return;
        };

        let (device, _queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("lunaria-parity-device"),
            ..Default::default()
        }))
        .expect("request wgpu device");

        let _module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("common.wgsl"),
            source: wgpu::ShaderSource::Wgsl(COMMON_WGSL.into()),
        });
    }
}
