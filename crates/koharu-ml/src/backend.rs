use anyhow::{Result, bail};
use koharu_runtime::{Backend, Device, Hardware};
use koharu_torch::{Cuda, Kind};

/// Makes the CUDA device the calling thread's current one, which libtorch
/// reads where an operation doesn't take the device from its tensors:
/// `scaled_dot_product_attention` picks its kernel by the current device, so
/// on a second GPU it would run the math fallback over the whole score
/// matrix (koharu-rs/koharu#1408). Every model call makes it current.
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
    if let Err(error) = Cuda::set_device(device.index as i64) {
        tracing::warn!(%error, "libtorch's current device was not set");
    }
}

/// Gives `device` what libtorch's caching allocator keeps of the tensors
/// freed since: it holds them for its own next allocations, and the device
/// counts them as used. It does nothing before the runtime has loaded libtorch,
/// as there is no libtorch to ask, and on the CPU. Fails open.
pub fn empty_cache(device: &Device) {
    if !crate::READY.initialized() {
        return;
    }
    // Empties the calling thread's current device.
    make_current(device);
    if let Err(error) = koharu_torch::empty_cache() {
        tracing::warn!(%error, "libtorch's cache wasn't emptied");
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
                Cuda::set_user_enabled_cudnn(matches!(&self.backend, Backend::Cuda));
                Ok(koharu_torch::Device::Cuda(self.index))
            }
            // libtorch has no Vulkan build, so the runtime installs its CPU one.
            Backend::Vulkan if self.index == 0 => Ok(koharu_torch::Device::Cpu),
            Backend::Vulkan => {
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

/// The precision a model runs in on `device`: BF16 where the GPU computes in
/// it, F32 elsewhere.
pub(crate) fn precision(device: koharu_torch::Device) -> Kind {
    let hardware = Hardware::discover();
    let device_supports_bfloat16 = hardware
        .device()
        .is_some_and(|device| match &device.backend {
            Backend::Cuda => device.compute_capability() >= 80,
            Backend::Rocm => device
                .target()
                .is_some_and(|target| target.starts_with("gfx11") || target.starts_with("gfx12")),
            Backend::Cpu | Backend::Vulkan | Backend::Other(_) => false,
        });

    if matches!(device, koharu_torch::Device::Cuda(_)) && device_supports_bfloat16 {
        Kind::BFloat16
    } else {
        Kind::Float
    }
}
