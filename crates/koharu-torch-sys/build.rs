use std::{
    env,
    path::{Path, PathBuf},
};

use anyhow::Result;
use koharu_bindgen::Generator;

/// The shim, then libtorch's libraries: the bindings resolve each function
/// from the first of these that exports it. The shim's own functions are
/// `aten_*`; libtorch's C API (`aoti_torch_*`) lives in `torch_cpu`.
const LIBRARIES: &[&str] = &["koharu-torch", "torch_cpu", "torch"];

/// The shim's functions and libtorch's own C API.
const FUNCTIONS: &str = "^(aten|aoti_torch|torch)_.*";
/// libtorch's per-backend C functions, which its headers declare whatever
/// the build, but only some builds export: `aoti_torch_mps_*` only a Metal
/// one, and `aoti_torch_cpu_*` only one with MKL and oneDNN.
const BACKENDS: &str = "^aoti_torch_(mps|cpu)_.*";

fn main() -> Result<()> {
    let crate_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("Cargo sets it"));
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo sets it"));
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=wrapper.h");
    println!("cargo:rerun-if-changed=include");

    generate(&crate_dir, &out.join("bindings.rs"))?;

    // koharu-torch generates its tensor methods from the bindings, and from
    // the header the shim generates its operator functions into.
    println!(
        "cargo::metadata=bindings={}",
        out.join("bindings.rs").display()
    );
    println!(
        "cargo::metadata=operators={}",
        crate_dir.join("include/koharu_torch_aten.h").display()
    );
    Ok(())
}

fn generate(crate_dir: &Path, output: &Path) -> Result<()> {
    Generator::from_header(crate_dir.join("wrapper.h"), LIBRARIES[0])
        .with_libraries(LIBRARIES)
        .with_bindgen(|builder| {
            builder
                .clang_arg(format!("-I{}", crate_dir.join("include").display()))
                // libtorch's C headers are C++ underneath: `using` aliases
                // and its header-only types.
                .clang_args(["-x", "c++", "-std=c++17"])
                // bindgen only parses declarations, so MSVC's STL may be newer
                // than libclang (VS 18's STL asserts on Clang < 22, STL1000).
                .clang_arg("-D_ALLOW_COMPILER_AND_STL_VERSION_MISMATCH")
                .layout_tests(false)
                .allowlist_function(FUNCTIONS)
                .blocklist_function(BACKENDS)
                .allowlist_var("AOTI_TORCH_SUCCESS")
                .prepend_enum_name(false)
        })
        .write_to_file(output)
}
