use std::{
    ffi::c_void,
    path::{Path, PathBuf},
};

use anyhow::Result;
use strum::IntoEnumIterator;

use crate::{
    Store, download,
    hardware::Target,
    runtime::{Package, RuntimePackage, loader, sealed},
    source::extract,
};

pub(crate) const VERSION: &str = "10.2.0";
pub(crate) const INDEX: &str = "https://stable.repo.amd.com/rocm/core/whl-next";

#[derive(Clone, Copy, strum::Display, strum::EnumIter)]
enum Library {
    #[strum(serialize = "_rocm_sdk_core/bin/amd_comgr.dll")]
    Comgr,
    #[strum(serialize = "_rocm_sdk_core/bin/rocm_kpack.dll")]
    Kpack,
    #[strum(serialize = "_rocm_sdk_core/bin/rocm-openblas.dll")]
    OpenBlas,
    #[strum(serialize = "_rocm_sdk_core/bin/amdhip64_7.dll")]
    Hip,
    #[strum(serialize = "_rocm_sdk_core/bin/hiprtc-builtins0717.dll")]
    HipRtcBuiltins,
    #[strum(serialize = "_rocm_sdk_core/bin/hiprtc0717.dll")]
    HipRtc,
    #[strum(serialize = "_rocm_sdk_libraries/bin/rocrand.dll")]
    RocRand,
    #[strum(serialize = "_rocm_sdk_libraries/bin/hiprand.dll")]
    HipRand,
    #[strum(serialize = "_rocm_sdk_libraries/bin/origami.dll")]
    Origami,
    #[strum(serialize = "_rocm_sdk_libraries/bin/libtensilelite-host.dll")]
    TensileLiteHost,
    #[strum(serialize = "_rocm_sdk_libraries/bin/libhipblaslt.dll")]
    HipBlasLt,
    #[strum(serialize = "_rocm_sdk_libraries/bin/rocblas.dll")]
    RocBlas,
    #[strum(serialize = "_rocm_sdk_libraries/bin/hipblas.dll")]
    HipBlas,
    #[strum(serialize = "_rocm_sdk_libraries/bin/rocfft.dll")]
    RocFft,
    #[strum(serialize = "_rocm_sdk_libraries/bin/hipfft.dll")]
    HipFft,
    #[strum(serialize = "_rocm_sdk_libraries/bin/rocsolver.dll")]
    RocSolver,
    #[strum(serialize = "_rocm_sdk_libraries/bin/hipsolver.dll")]
    HipSolver,
    #[strum(serialize = "_rocm_sdk_libraries/bin/rocsparse.dll")]
    RocSparse,
    #[strum(serialize = "_rocm_sdk_libraries/bin/hipsparse.dll")]
    HipSparse,
    #[strum(serialize = "_rocm_sdk_libraries/bin/MIOpen.dll")]
    MiOpen,
}

pub(crate) fn wheel_platform() -> Result<&'static str> {
    if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        Ok("win_amd64")
    } else {
        anyhow::bail!("ROCm packages support only Windows x86_64")
    }
}

pub(crate) type Rocm = Target;

impl Rocm {
    pub(crate) async fn probe(self) -> Result<usize> {
        type GetDeviceCount = unsafe extern "C" fn(*mut i32) -> i32;
        type GetDeviceProperties = unsafe extern "C" fn(*mut c_void, i32) -> i32;

        #[repr(C, align(64))]
        struct Properties([u8; 64 * 1024]);

        let root = self.install().await?;
        let path = root.join("_rocm_sdk_core/bin/amdhip64_7.dll");

        let library: libloading::Library = unsafe {
            libloading::os::windows::Library::load_with_flags(
                &path,
                libloading::os::windows::LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR
                    | libloading::os::windows::LOAD_LIBRARY_SEARCH_SYSTEM32,
            )?
            .into()
        };

        let get_device_count = unsafe { *library.get::<GetDeviceCount>(b"hipGetDeviceCount\0")? };
        let get_device_properties =
            unsafe { *library.get::<GetDeviceProperties>(b"hipGetDevicePropertiesR0600\0")? };
        let mut count = 0;
        let status = unsafe { get_device_count(&mut count) };
        if status != 0 || !(0..=128).contains(&count) {
            anyhow::bail!("bundled ROCm reported status {status} and {count} devices");
        }

        let expected = self.to_string();
        for index in 0..count {
            let mut properties = Box::new(Properties([0; 64 * 1024]));
            if unsafe { get_device_properties(properties.0.as_mut_ptr().cast(), index) } != 0 {
                continue;
            }
            let target = properties
                .0
                .windows(3)
                .enumerate()
                .find_map(|(start, bytes)| {
                    if bytes != b"gfx" {
                        return None;
                    }
                    let suffix = properties.0[start + 3..]
                        .iter()
                        .take_while(|byte| byte.is_ascii_alphanumeric())
                        .count();
                    let target =
                        std::str::from_utf8(&properties.0[start..start + 3 + suffix]).ok()?;
                    target[3..]
                        .bytes()
                        .any(|byte| byte.is_ascii_digit())
                        .then_some(target)
                });
            if target != Some(expected.as_str()) {
                continue;
            }
            return Ok(index as usize);
        }
        anyhow::bail!("bundled ROCm cannot use {self}")
    }

    fn complete(self, path: &Path) -> bool {
        Library::iter().all(|library| path.join(library.to_string()).is_file())
    }
}

impl sealed::Sealed for Rocm {}

impl Package for Rocm {
    async fn install(self) -> Result<PathBuf> {
        let platform = wheel_platform()?;
        let path = Store::root()
            .join("rocm")
            .join(VERSION)
            .join(self.to_string());
        Store::directory(
            path,
            move |path| self.complete(path),
            move |stage| async move {
                for (url, pattern) in [
                    (
                        format!(
                            "{INDEX}/rocm-sdk-core/rocm_sdk_core-{VERSION}-py3-none-{platform}.whl"
                        ),
                        "_rocm_sdk_core/**/*",
                    ),
                    (
                        format!(
                            "{INDEX}/rocm-sdk-libraries/rocm_sdk_libraries-{VERSION}-py3-none-{platform}.whl"
                        ),
                        "_rocm_sdk_libraries/**/*",
                    ),
                    (
                        format!(
                            "{INDEX}/rocm-sdk-device-{self}/rocm_sdk_device_{self}-{VERSION}-py3-none-{platform}.whl"
                        ),
                        "_rocm_sdk_libraries/**/*",
                    ),
                ] {
                    let archive = tempfile::Builder::new().suffix(".whl").tempfile()?;
                    download::fetch(&url, archive.path()).await?;
                    extract(archive.path(), &stage, &[pattern]).await?;
                }
                Ok(())
            },
        )
        .await
    }
}

impl RuntimePackage for Rocm {
    const NAME: &'static str = "ROCm";

    async fn activate(self) -> Result<()> {
        let root = self.install().await?;
        for library in Library::iter() {
            loader::load(root.join(library.to_string()), true)?;
        }
        Ok(())
    }
}
