use anyhow::Context;
use koharu_runtime::{Feature, Hardware, Runtime};
use tokio::sync::OnceCell;

mod backend;
mod image;
mod nn;

pub mod charspot;
pub mod koharu_layout_3;
pub mod lama;

pub use backend::{empty_cache, make_current};
pub use koharu_runtime::{Backend, Device, DeviceType};
pub use koharu_torch as torch;

static READY: OnceCell<Device> = OnceCell::const_new();

/// Initializes every process-wide native runtime used by Koharu.
///
/// Concurrent callers share one attempt. A failed attempt may be retried; any
/// backend that completed successfully is retained and is not initialized
/// again. Retry timing belongs to the application bootstrap rather than this
/// deterministic, single-attempt API.
#[tracing::instrument(skip_all)]
pub async fn init() -> anyhow::Result<()> {
    start(|| Runtime::discover([Feature::Torch])).await
}

/// [`init`] for a process that runs every model on the CPU: it loads
/// LibTorch's CPU build even beside a GPU, as the GPU builds have no MKL,
/// oneDNN or OpenMP and run the CPU many times slower. A process holds one
/// LibTorch, so this must come before anything else starts it, and
/// [`device`] reports the CPU afterwards.
#[tracing::instrument(skip_all)]
pub async fn init_cpu() -> anyhow::Result<()> {
    start(|| Runtime::cpu([Feature::Torch])).await
}

async fn start(plan: impl FnOnce() -> anyhow::Result<Runtime>) -> anyhow::Result<()> {
    READY
        .get_or_try_init(|| async {
            let runtime = plan()?;
            let device = runtime
                .initialize()
                .await
                .context("failed to initialize runtimes")?;
            backend::release_fft_plans_at_exit();
            Ok::<Device, anyhow::Error>(device)
        })
        .await?;
    Ok(())
}

/// The device a model loads on, once the runtime is downloaded and loaded. Ask
/// here rather than keeping an earlier [`device`]: ROCm's device index is only
/// known after the runtime has started.
pub async fn ready(cpu: bool) -> anyhow::Result<Device> {
    init().await?;
    Ok(device(cpu))
}

/// Returns the runtime-owned device selected for every model backend.
#[must_use]
pub fn device(cpu: bool) -> Device {
    if cpu {
        Device::cpu()
    } else if let Some(device) = READY.get() {
        device.clone()
    } else if let Some(device) = Hardware::discover().device() {
        device.clone()
    } else {
        tracing::warn!("GPU is not available, falling back to CPU");
        Device::cpu()
    }
}

macro_rules! model_repository {
    ($repository:literal @ $revision:literal { $($name:ident = $filename:literal),+ $(,)? }) => {
        $(
            const $name: koharu_runtime::HuggingFaceFile<'static> =
                koharu_runtime::HuggingFaceFile::pinned(
                    $repository,
                    $revision,
                    $filename,
                );
        )+
    };
}

pub(crate) use model_repository;
