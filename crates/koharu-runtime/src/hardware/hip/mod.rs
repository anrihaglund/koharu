mod targets;

pub(crate) use targets::Target;

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
mod windows;

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
pub(super) fn probe() -> Vec<crate::Device> {
    windows::probe()
}

#[cfg(not(all(target_os = "windows", target_arch = "x86_64")))]
pub(super) fn probe() -> Vec<crate::Device> {
    Vec::new()
}
