use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use strum::EnumProperty;

use crate::{
    Hardware, Store, download,
    runtime::{
        DiscoverablePackage, Package, RuntimePackage, graph::Component, loader, packages::Cuda,
        sealed,
    },
    source::extract,
};

const RELEASE: &str = "v2.13.0.7";

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, strum::Display, strum::EnumProperty)]
pub enum Torch {
    #[strum(
        serialize = "cpu",
        props(
            windows = "libiomp5md.dll,c10.dll,torch_global_deps.dll,torch_cpu.dll,torch.dll,koharu-torch.dll"
        )
    )]
    Cpu,
    #[strum(
        serialize = "cuda",
        props(
            windows = "c10.dll,c10_cuda.dll,caffe2_nvrtc.dll,torch_global_deps.dll,torch_cpu.dll,torch_cuda.dll,torch.dll,koharu-torch.dll"
        )
    )]
    Cuda,
    #[strum(
        serialize = "hip",
        props(
            windows = "c10.dll,c10_hip.dll,caffe2_nvrtc.dll,torch_global_deps.dll,torch_cpu.dll,torch_hip.dll,torch.dll,koharu-torch.dll"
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

    fn complete(self, root: &Path) -> bool {
        self.library_names()
            .is_ok_and(|names| names.into_iter().all(|name| root.join(name).is_file()))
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

impl Package for Torch {
    async fn install(self) -> Result<PathBuf> {
        let path = Store::root()
            .join("torch")
            .join(RELEASE)
            .join(self.to_string());
        let asset = self.asset()?;

        Store::directory(
            path,
            move |path| self.complete(path),
            move |stage| async move {
                let url = format!(
                    "https://github.com/koharu-rs/torch/releases/download/{RELEASE}/{asset}"
                );
                let archive = tempfile::Builder::new().suffix(".tar.gz").tempfile()?;
                download::fetch(&url, archive.path()).await?;
                extract(archive.path(), &stage, &["**/*.dll"])
            },
        )
        .await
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
        tracing::warn!("no supported Torch accelerator was discovered; using CPU");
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
        let directory = self.install().await?;
        for library in self.library_names()? {
            loader::load(directory.join(library), false)?;
        }
        Ok(())
    }
}
