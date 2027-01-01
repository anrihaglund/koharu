use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use koharu_torch_sys::{LIBTORCH, SHIM};
use strum::EnumProperty;

use crate::{
    Hardware, Store, download,
    runtime::{
        DiscoverablePackage, Package, RuntimePackage, graph::Component, loader, packages::Cuda,
        sealed,
    },
    source::extract,
};

/// The shim's library, which the shim release carries alone: libtorch's own
/// archive has none.
const SHIM_LIBRARY: &str = "koharu-torch.dll";

/// libtorch's libraries, and on AMD GPUs the kernels of AOTriton, libtorch's
/// fused attention there, which it reads from `aotriton.images` beside its
/// own library.
const LIBTORCH_FILES: &[&str] = &["**/*.dll", "**/aotriton.images/**"];

/// Without its kernels, AOTriton fails every fused attention as an invalid
/// kernel image.
const AOTRITON_KERNELS: &str = "aotriton.images";

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, strum::Display, strum::EnumProperty)]
pub enum Torch {
    #[strum(
        serialize = "cpu",
        props(windows = "libiomp5md.dll,c10.dll,torch_global_deps.dll,torch_cpu.dll,torch.dll")
    )]
    Cpu,
    #[strum(
        serialize = "cuda",
        props(
            windows = "c10.dll,c10_cuda.dll,caffe2_nvrtc.dll,torch_global_deps.dll,torch_cpu.dll,torch_cuda.dll,torch.dll"
        )
    )]
    Cuda,
    #[strum(
        serialize = "hip",
        props(
            windows = "c10.dll,c10_hip.dll,caffe2_nvrtc.dll,torch_global_deps.dll,torch_cpu.dll,aotriton_v2.dll,torch_hip.dll,torch.dll"
        )
    )]
    Rocm,
}

impl Torch {
    pub fn library_names(self) -> Result<impl Iterator<Item = &'static str>> {
        Ok(self
            .get_str("windows")
            .with_context(|| format!("Torch {self} does not support this target"))?
            .split(','))
    }

    /// Whether `root` holds all of libtorch for this variant.
    fn libtorch_complete(self, root: &Path) -> bool {
        self.library_names()
            .is_ok_and(|names| names.into_iter().all(|name| root.join(name).is_file()))
            && (self != Self::Rocm || root.join(AOTRITON_KERNELS).is_dir())
    }

    /// Whether `root` holds the shim built for this variant.
    fn shim_complete(root: &Path) -> bool {
        root.join(SHIM_LIBRARY).is_file()
    }

    fn asset(self) -> Result<String> {
        let target = if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
            "x86_64-pc-windows-msvc"
        } else {
            anyhow::bail!("Torch {self} does not support this target")
        };
        Ok(format!("{target}-{self}.tar.gz"))
    }
}

impl sealed::Sealed for Torch {}

impl Torch {
    /// Downloads and unpacks `{asset}` of the `koharu-rs/torch` release `tag`
    /// into the store's `package` folder, which `complete` says is whole.
    async fn release(
        package: &str,
        tag: &'static str,
        asset: String,
        variant: Self,
        patterns: &'static [&'static str],
        complete: impl Fn(&Path) -> bool + Send + Sync,
    ) -> Result<PathBuf> {
        let path = Store::root()
            .join(package)
            .join(tag)
            .join(variant.to_string());

        Store::directory(path, complete, move |stage| async move {
            let url = format!("https://github.com/koharu-rs/torch/releases/download/{tag}/{asset}");
            let archive = tempfile::Builder::new().suffix(".tar.gz").tempfile()?;
            download::fetch(&url, archive.path()).await?;
            extract(archive.path(), &stage, patterns).await
        })
        .await
    }

    /// libtorch's folder, downloaded if it is not in the store.
    async fn libtorch(self) -> Result<PathBuf> {
        Self::release(
            "torch",
            LIBTORCH,
            self.asset()?,
            self,
            LIBTORCH_FILES,
            move |path| self.libtorch_complete(path),
        )
        .await
    }

    /// The shim's folder, downloaded if it is not in the store. The shim is
    /// released apart from libtorch, built against the libtorch of `LIBTORCH`.
    async fn shim(self) -> Result<PathBuf> {
        Self::release(
            "koharu-torch",
            SHIM,
            self.asset()?,
            self,
            &["**/*.dll"],
            Self::shim_complete,
        )
        .await
    }
}

impl Package for Torch {
    /// Installs libtorch and the shim, and returns libtorch's folder.
    async fn install(self) -> Result<PathBuf> {
        let (libtorch, shim) = futures::join!(self.libtorch(), self.shim());
        shim?;
        libtorch
    }
}

impl DiscoverablePackage for Torch {
    fn discover(hardware: &Hardware) -> Option<Self> {
        if !cfg!(all(target_os = "windows", target_arch = "x86_64")) {
            return None;
        }
        if hardware.supports_cuda() {
            return Some(Self::Cuda);
        }
        if hardware.supports_rocm() {
            return Some(Self::Rocm);
        }
        tracing::warn!("no Torch accelerator is selected; using the CPU build");
        Some(Self::Cpu)
    }
}

impl RuntimePackage for Torch {
    const NAME: &'static str = "Torch";

    fn dependencies(self, hardware: &Hardware) -> Result<Vec<Component>> {
        match self {
            Self::Cpu => Ok(Vec::new()),
            Self::Rocm => Ok(vec![Component::Rocm(hardware.rocm_target()?)]),
            Self::Cuda => {
                let packages = [
                    Cuda::Runtime13,
                    Cuda::JitLink13,
                    Cuda::Rtc13,
                    Cuda::Blas13,
                    Cuda::Fft12,
                    Cuda::Rand10,
                    Cuda::Sparse12,
                    Cuda::Solver12,
                    Cuda::Dnn925,
                ];
                Ok(packages.into_iter().map(Component::Cuda).collect())
            }
        }
    }

    async fn activate(self) -> Result<()> {
        let libtorch = self.libtorch().await?;
        let shim = self.shim().await?;
        for library in self.library_names()? {
            loader::load(libtorch.join(library), false)?;
        }
        // The shim finds libtorch's libraries already loaded, not beside it.
        loader::load(shim.join(SHIM_LIBRARY), false)
    }
}
