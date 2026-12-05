# phf_generator 0.8.0 (patched)

Copy of `phf_generator` 0.8.0 from https://github.com/sfackler/rust-phf (MIT licensed), used
through `[patch.crates-io]` in the root `Cargo.toml`.

The only change is in `Cargo.toml`: `rand` 0.7 became `rand` 0.8.6 (features `small_rng`).
`src/lib.rs` is unchanged: it only uses `SmallRng::seed_from_u64`, `sample_iter` and `Standard`,
which rand 0.8 provides unchanged.

Why: `selectors` 0.24 (a dependency of Tauri's `kuchikiki`) generates hash tables in its build
script through `phf_codegen` 0.8 and this crate. Both pin `rand` 0.7, which has no patched
release for RUSTSEC-2026-0097 / GHSA-cq8v-f236-94qc. Nothing here runs in the app: the crate is
only compiled for build scripts.

Remove this directory and the `[patch.crates-io]` entry once Tauri's `kuchikiki`/`selectors`
chain no longer pulls `phf_generator` 0.8.
