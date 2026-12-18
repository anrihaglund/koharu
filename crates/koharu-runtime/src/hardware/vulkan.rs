pub(super) fn probe() -> bool {
    unsafe { libloading::Library::new("vulkan-1.dll").is_ok() }
}
