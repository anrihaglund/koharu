use anyhow::{Result, bail};
use koharu_runtime::{Backend, Device, Hardware};
use koharu_torch::{Cuda, Kind, nn};
use std::sync::OnceLock;

/// `c10::cuda::set_device`, resolved once from the libtorch the runtime store
/// ships. The prebuilt `koharu-torch` shim predates the aten FFI, so the
/// symbol comes from `c10_cuda.dll` itself; the pinned torch version keeps
/// the mangled name stable, and a missing symbol fails open with a warning.
type SetDevice = unsafe extern "system" fn(i8, bool);
static SET_DEVICE: OnceLock<Result<SetDevice, String>> = OnceLock::new();

/// Makes the CUDA device the calling thread's current one, which libtorch
/// reads where an operation doesn't take the device from its tensors:
/// `scaled_dot_product_attention` picks its kernel by the current device, so
/// on a second GPU it would run the math fallback over the whole score
/// matrix (koharu-rs/koharu#1408). Every model call makes it current, as
/// ggml, which llama.cpp runs here on, sets it too.
pub fn make_current(device: &Device) {
    if device.backend != Backend::Cuda || Cuda::device_count() <= 0 {
        return;
    }
    if device.index >= Cuda::device_count() as usize {
        tracing::warn!(
            index = device.index,
            "the configured CUDA device is not present; leaving the current device alone"
        );
        return;
    }
    match SET_DEVICE.get_or_init(|| {
        // c10_cuda.dll is already in the process once torch is loaded, so
        // loading it by name resolves the loaded module rather than a path.
        let library = unsafe { libloading::Library::new("c10_cuda.dll") }
            .map_err(|error| format!("c10_cuda.dll is not loaded: {error}"));
        library.and_then(|library| {
            unsafe { library.get::<SetDevice>(b"?set_device@cuda@c10@@YAXC_N@Z") }
                .map(|symbol| *symbol)
                .map_err(|error| format!("c10_cuda.dll does not export set_device: {error}"))
        })
    }) {
        Ok(set_device) => unsafe { set_device(device.index as i8, false) },
        Err(error) => tracing::warn!(%error, "libtorch's current device was not set"),
    }
}

pub(crate) trait TryIntoDevice<T> {
    fn try_into_device(self) -> Result<T>;
}

impl TryIntoDevice<koharu_torch::Device> for Device {
    fn try_into_device(self) -> Result<koharu_torch::Device> {
        match &self.backend {
            Backend::Cpu => Ok(koharu_torch::Device::Cpu),
            Backend::Cuda | Backend::Rocm => {
                // PyTorch's cuDNN switch controls MIOpen on ROCm. MIOpen is not reliable
                // on Windows and causes runtime issues, so disable it there.
                Cuda::set_user_enabled_cudnn(if cfg!(windows) {
                    matches!(&self.backend, Backend::Cuda)
                } else {
                    true
                });
                Ok(koharu_torch::Device::Cuda(self.index))
            }
            Backend::Vulkan if self.index == 0 => Ok(if koharu_torch::utils::has_vulkan() {
                koharu_torch::Device::Vulkan
            } else {
                koharu_torch::Device::Cpu
            }),
            Backend::Metal
                if self.index == 0 && cfg!(all(target_os = "macos", target_arch = "aarch64")) =>
            {
                Ok(koharu_torch::Device::Mps)
            }
            Backend::Vulkan | Backend::Metal => {
                bail!(
                    "Torch cannot address {} device index {}",
                    self.backend,
                    self.index
                )
            }
            Backend::Other(_) => bail!(
                "the {} backend cannot be represented by a Torch device",
                self.backend
            ),
        }
    }
}

pub(crate) fn set_precision(var_store: &mut nn::VarStore) {
    let hardware = Hardware::discover();
    let device_supports_bfloat16 = hardware
        .device()
        .is_some_and(|device| match &device.backend {
            Backend::Cuda => device.compute_capability() >= 80,
            Backend::Rocm => device.target().is_some_and(|target| {
                matches!(target, "gfx908" | "gfx90a" | "gfx942" | "gfx950")
                    || target.starts_with("gfx11")
                    || target.starts_with("gfx12")
            }),
            Backend::Cpu | Backend::Vulkan | Backend::Metal | Backend::Other(_) => false,
        });
    let use_bfloat16 =
        matches!(var_store.device(), koharu_torch::Device::Cuda(_)) && device_supports_bfloat16;

    if var_store.is_empty() {
        var_store.set_kind(if use_bfloat16 {
            Kind::BFloat16
        } else {
            Kind::Float
        });
    } else if use_bfloat16 {
        var_store.bfloat16();
    } else {
        var_store.float();
    }
}
