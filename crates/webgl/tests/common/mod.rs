//! A device on integra-webgl over a CPU GL context, for the tests.

use integra_render::{AdapterPolicy, choose_adapter};

/// A device (with every feature the adapter has) on integra-webgl over llvmpipe, or `None`
/// (skipped) where none may be opened: under WSL only through `scripts/soft.sh`.
pub fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let policy = AdapterPolicy::from_env();
    if policy == AdapterPolicy::CpuOnly && std::env::var("GALLIUM_DRIVER").as_deref() != Ok("llvmpipe") {
        eprintln!("skipped: run through scripts/soft.sh (only llvmpipe may be opened here)");
        return None;
    }
    let wanted = std::env::var("INTEGRA_ADAPTER").ok().map(|s| s.to_lowercase());
    let instance = match pollster::block_on(integra_webgl::native_instance(|infos| {
        choose_adapter(infos, policy, wanted.as_deref())
    })) {
        Ok(instance) => instance,
        Err(error) => {
            eprintln!("skipped: {error}");
            return None;
        }
    };
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("the GL adapter");
    let device = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: adapter.features(),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .expect("a device");
    Some(device)
}
