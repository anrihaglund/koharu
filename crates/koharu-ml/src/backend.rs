use anyhow::{Result, bail};
use koharu_runtime::{Backend, Device, Hardware};
use koharu_torch::{Cuda, Kind, Tensor};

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

/// Has the process free libtorch's cached cuFFT plans (LaMa's) as it exits.
///
/// torch_cuda keeps them in a static whose destructor runs while the DLL
/// unloads. On Windows the driver has torn down by then, and `cufftDestroy`
/// kills the process with an access violation in `nvcuda64.dll`. A C `atexit`
/// callback runs before any DLL unloads. It does not run for a process that
/// ends through `std::process::exit`, which skips the C runtime on Windows.
pub(crate) fn release_fft_plans_at_exit() {
    unsafe extern "C" {
        fn atexit(callback: extern "C" fn()) -> std::ffi::c_int;
    }

    extern "C" fn release() {
        for index in 0..Cuda::device_count() {
            // A size of zero empties the cache, and keeps a model still running
            // on another thread from filling it again. A failure can't be
            // reported this late, when thread-locals are already gone.
            let _ = Tensor::internal_cufft_set_plan_cache_max_size(index as i32, 0);
        }
    }

    // SAFETY: `release` takes no arguments, captures nothing and can't unwind.
    if unsafe { atexit(release) } != 0 {
        tracing::warn!("the FFT plans won't be freed at exit");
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
