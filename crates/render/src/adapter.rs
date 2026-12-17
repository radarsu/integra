//! Which adapter a headless renderer may open.
//!
//! On WSL (where `/dev/dxg` exists) the host GPU is the owner's display GPU, shared with Windows
//! through Direct3D 12: a GPU hang there freezes the whole host. So by default a headless renderer
//! there opens only a CPU adapter (lavapipe over Vulkan, llvmpipe over GL) and refuses anything
//! else before a device is requested. `INTEGRA_GPU=host` opens the GPU instead
//! ([`AdapterPolicy::HostGpu`]); `scripts/render.sh` sets it, under the sandbox's `gpu-run` (one
//! render at a time, with a wall limit), when the GPU is there and not paused. On WSL the GPU's
//! Vulkan driver is Mesa's Dozen (Vulkan over D3D12), which is not Vulkan-conformant and which
//! wgpu hides unless asked ([`AdapterPolicy::instance_flags`]). Machines without `/dev/dxg` rank
//! adapters as before: discrete, integrated, other, CPU, with `INTEGRA_ADAPTER` naming a
//! preferred one first and Vulkan, Metal or DX12 before GL between equals.
//!
//! `/dev/dxg` cannot be hidden from inside a process, nor can the `LD_LIBRARY_PATH` that puts the
//! host's GPU libraries in reach, so CPU renders and pixel tests are started through
//! `scripts/soft.sh`; this module is the guard that turns a mistake into an error instead of a
//! frame on the GPU.

/// Where adapters may come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdapterPolicy {
    /// Any adapter, strongest first (no `/dev/dxg`).
    Any,
    /// CPU rasterisers only (WSL without `INTEGRA_GPU=host`).
    CpuOnly,
    /// WSL with `INTEGRA_GPU=host`: any adapter, strongest first, Dozen's included.
    HostGpu,
}

impl AdapterPolicy {
    /// The policy for this process: [`AdapterPolicy::CpuOnly`] where `/dev/dxg` exists, unless
    /// `INTEGRA_GPU=host`.
    pub fn from_env() -> AdapterPolicy {
        let wsl = cfg!(not(target_arch = "wasm32")) && std::path::Path::new("/dev/dxg").exists();
        AdapterPolicy::of(wsl, std::env::var("INTEGRA_GPU").ok().as_deref())
    }

    /// The policy for a machine that has (`wsl`) or lacks `/dev/dxg`, given `INTEGRA_GPU`.
    pub fn of(wsl: bool, integra_gpu: Option<&str>) -> AdapterPolicy {
        match (wsl, integra_gpu == Some("host")) {
            (false, _) => AdapterPolicy::Any,
            (true, false) => AdapterPolicy::CpuOnly,
            (true, true) => AdapterPolicy::HostGpu,
        }
    }

    /// The wgpu instance flags this policy needs: under [`AdapterPolicy::HostGpu`] wgpu must show
    /// non-conformant Vulkan drivers, or Dozen (the only Vulkan driver for the GPU on WSL) is hidden.
    pub fn instance_flags(self) -> wgpu::InstanceFlags {
        match self {
            AdapterPolicy::HostGpu => {
                wgpu::InstanceFlags::default() | wgpu::InstanceFlags::ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER
            }
            AdapterPolicy::Any | AdapterPolicy::CpuOnly => wgpu::InstanceFlags::default(),
        }
    }
}

/// The index of the adapter to open among `adapters`, or why none may be opened. `wanted`
/// (`INTEGRA_ADAPTER`, lowercase) names a preferred adapter by name or backend.
pub fn choose_adapter(
    adapters: &[wgpu::AdapterInfo],
    policy: AdapterPolicy,
    wanted: Option<&str>,
) -> Result<usize, String> {
    let rank = |info: &wgpu::AdapterInfo| {
        let named = wanted.is_some_and(|w| {
            info.name.to_lowercase().contains(w) || format!("{:?}", info.backend).to_lowercase().contains(w)
        });
        let kind = match info.device_type {
            wgpu::DeviceType::DiscreteGpu => 4,
            wgpu::DeviceType::IntegratedGpu => 3,
            wgpu::DeviceType::Other | wgpu::DeviceType::VirtualGpu => 2,
            wgpu::DeviceType::Cpu => 1,
        };
        // Between equals, a backend that reaches `Tier::High` over GL's `Fallback`.
        (named, kind, info.backend != wgpu::Backend::Gl)
    };
    let allowed = |info: &wgpu::AdapterInfo| policy != AdapterPolicy::CpuOnly || info.device_type == wgpu::DeviceType::Cpu;
    if let Some((index, _)) =
        adapters.iter().enumerate().filter(|(_, info)| allowed(info)).max_by_key(|(_, info)| rank(info))
    {
        return Ok(index);
    }
    if adapters.is_empty() {
        return Err("no adapter at all (no Vulkan or GL driver?)".into());
    }
    let seen: Vec<String> =
        adapters.iter().map(|a| format!("{} ({:?}, {:?})", a.name, a.backend, a.device_type)).collect();
    Err(format!(
        "refusing to render on a GPU under WSL (/dev/dxg exists): only a CPU adapter (lavapipe, llvmpipe) \
         may be opened here, and none was found among: {}. Start the tool through scripts/soft.sh, or through \
         scripts/render.sh for the GPU (INTEGRA_GPU=host, under gpu-run)",
        seen.join(", ")
    ))
}

/// Under [`AdapterPolicy::CpuOnly`], point the Vulkan loader only at lavapipe and Mesa's GL at
/// llvmpipe, for every variable the environment does not already set. Natively, call it before
/// other threads start (it writes the process environment).
pub fn prefer_software(policy: AdapterPolicy) {
    if policy != AdapterPolicy::CpuOnly || cfg!(target_arch = "wasm32") {
        return;
    }
    const LAVAPIPE: &str = "/usr/share/vulkan/icd.d/lvp_icd.json";
    for (key, value) in [
        ("VK_ICD_FILENAMES", LAVAPIPE),
        ("VK_DRIVER_FILES", LAVAPIPE),
        ("LIBGL_ALWAYS_SOFTWARE", "1"),
        ("GALLIUM_DRIVER", "llvmpipe"),
    ] {
        if std::env::var_os(key).is_none() {
            // SAFETY: documented on `Gpu::headless`: called before other threads start.
            unsafe { std::env::set_var(key, value) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(name: &str, device_type: wgpu::DeviceType, backend: wgpu::Backend) -> wgpu::AdapterInfo {
        wgpu::AdapterInfo { name: name.into(), ..wgpu::AdapterInfo::new(device_type, backend) }
    }

    fn sandbox() -> Vec<wgpu::AdapterInfo> {
        vec![
            info("NVIDIA GeForce RTX", wgpu::DeviceType::DiscreteGpu, wgpu::Backend::Vulkan),
            info("llvmpipe (LLVM 19, 256 bits)", wgpu::DeviceType::Cpu, wgpu::Backend::Vulkan),
            info("D3D12 (NVIDIA)", wgpu::DeviceType::Other, wgpu::Backend::Gl),
        ]
    }

    #[test]
    fn wsl_means_cpu_only_unless_the_host_gpu_is_asked_for() {
        assert_eq!(AdapterPolicy::of(true, None), AdapterPolicy::CpuOnly);
        assert_eq!(AdapterPolicy::of(true, Some("1")), AdapterPolicy::CpuOnly);
        assert_eq!(AdapterPolicy::of(true, Some("host")), AdapterPolicy::HostGpu);
        assert!(AdapterPolicy::HostGpu.instance_flags().contains(wgpu::InstanceFlags::ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER));
        assert!(!AdapterPolicy::CpuOnly.instance_flags().contains(wgpu::InstanceFlags::ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER));
        assert_eq!(AdapterPolicy::of(false, None), AdapterPolicy::Any);
    }

    #[test]
    fn cpu_only_opens_the_cpu_adapter_even_when_a_gpu_is_named() {
        assert_eq!(choose_adapter(&sandbox(), AdapterPolicy::CpuOnly, None), Ok(1));
        let mut both = sandbox();
        both.push(info("llvmpipe (LLVM 19, 256 bits)", wgpu::DeviceType::Cpu, wgpu::Backend::Gl));
        assert_eq!(choose_adapter(&both, AdapterPolicy::CpuOnly, Some("llvmpipe")), Ok(1), "Vulkan over GL");
        assert_eq!(choose_adapter(&sandbox(), AdapterPolicy::CpuOnly, Some("nvidia")), Ok(1));
    }

    #[test]
    fn cpu_only_refuses_gpus_and_names_what_it_saw() {
        let gpus: Vec<_> = sandbox().into_iter().filter(|a| a.device_type != wgpu::DeviceType::Cpu).collect();
        let error = choose_adapter(&gpus, AdapterPolicy::CpuOnly, None).unwrap_err();
        assert!(error.contains("NVIDIA GeForce RTX") && error.contains("D3D12 (NVIDIA)"), "{error}");
        assert!(choose_adapter(&[], AdapterPolicy::CpuOnly, None).is_err());
    }

    #[test]
    fn elsewhere_the_strongest_or_the_named_adapter_wins() {
        assert_eq!(choose_adapter(&sandbox(), AdapterPolicy::Any, None), Ok(0));
        assert_eq!(choose_adapter(&sandbox(), AdapterPolicy::Any, Some("llvmpipe")), Ok(1));
        assert_eq!(choose_adapter(&sandbox(), AdapterPolicy::Any, Some("gl")), Ok(2));
    }
}
