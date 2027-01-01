# Koharu Project Rules

Record only durable, repository-specific constraints and decision rules: no file layouts, temporary paths, model inventories, helper names or other details a refactor may change. Generic Rust, TypeScript, testing, formatting and Git practice is assumed. Comments explain ownership, invariants, upstream mapping or deliberate divergence, not straightforward code.

## Change Policy

- Never add backward compatibility. When an API, schema, configuration or ownership boundary changes, update every in-repository consumer and delete the replaced form (no aliases, forwarding layers, compatibility parsers or cosmetic renames); prefer a coherent ownership redesign.
- Keep responsibilities self-contained: defaults and provider-specific behavior belong to the component that owns them, not a central special-case list. Remove dead abstractions and one-use helpers when direct code is clearer.

## Source Boundaries

- Keep safe public APIs separate from unsafe FFI, dynamic loading and build integration.
- Never hand-edit generated or derived source; change its authoritative input and run the generator.
- Never commit credentials, model weights, datasets, generated outputs or machine-specific artifacts.

## ML Architecture

- Give models a consistent public lifecycle with model-specific inputs and outputs. Keep network ownership and weight loading separate from pre/postprocessing, slicing and public result types; avoid pass-through types and layers that own no real responsibility.
- Accept a device abstraction at the model boundary, convert it once, and avoid unnecessary transfers or synchronization. Use the established runtime and variable-store loading paths unless proven insufficient. Disable gradient tracking during inference.
- Make the `VarStore` in the backend's precision (`crate::backend::precision(device)`); `load` casts each weight into its kind. A store of another kind under a BF16 backend crashes at the first linear with a dtype mismatch.

## Storage

- Projects are single-file `.khr` SQLite containers (application id "KHFR", distinct from upstream's "KHRU"). Never reintroduce the legacy `.khrproj` folder format: existing folders auto-convert to `.khr` on open and are retired as `.khrproj.backup`.
- Outside the storage crate, read blob bytes only through `koharu-scene` (`Snapshot::read_blob`) or storage's `Blobs::get`; never expose or depend on on-disk blob paths.
- Garbage collection is explicit and lease-protected (live blob handles hold leases) and never runs inside the save transaction.

## Upstream Alignment

- Keep ports structurally traceable to a commit-pinned reference implementation. Preserve checkpoint-affecting names, construction order, parameter paths, tensor layouts, execution order and postprocessing semantics, and explain intentional divergences next to the affected code.
- Treat missing or unexpected weights as an architecture or parameter-name mismatch before changing the loader. Compare ports on identical inputs using structured outputs (shapes, ranges, boxes, scores, masks, ordering).

## Performance

- Benchmark on the actual target device with representative inputs, accounting for asynchronous accelerator execution and keeping asset loading and model warm-up outside the timed region. Remove redundant transfers, synchronization, allocations and per-pixel host loops before adding concurrency or caching. Report device, input size, baseline, result and correctness difference.

## Verification

- Optimize for fast iteration: run the smallest relevant check or focused test once, in the debug profile. Do not run full suites, rerun unchanged tests or builds, use other profiles, or run end-to-end tests unless the user explicitly asks.
- A `test.bat` step that compiles runs through `:cargo`, so that pruning `target` keeps what it used, and never reaches Cargo through `bun run --filter`, which hides Cargo's log from the recorder.
- In-app verification and pipeline runs use the user's "debug" project, never their private projects.
- Build the debug app with `cargo build --workspace --tests --bin koharu`, the selection `test.bat` compiles, so `test.bat prune` keeps its dependencies. Plain `cargo build --bin koharu` and `cargo tauri dev` resolve other features and compile many crates a second time.

## Release

- The updater must stay removed (the app never auto-updates), and `tauri.windows.conf.json` must keep the Azure `signCommand` removed or NSIS bundling fails.

## Desktop

- The interface is dark mode only; never add a light palette, theme switching or an appearance setting.
- Rendering: canvas pixels are presented through the `koharu-canvas` WASM module and WebGPU inside the CEF webview. Keep durable scene preparation and export native, keep transient canvas interaction in the browser, and validate WebGPU presentation through the final desktop window.
- On the web target, dropping wgpu devices, textures and buffers frees nothing; destroy what must be released at a known time (a canvas destroys its device on disposal).
- Debugging: debug builds must expose the CEF remote debugging endpoint at `http://127.0.0.1:4000` through CEF's command-line arguments. Inspect and automate the WebView with `chrome-devtools-mcp --browser-url=http://127.0.0.1:4000`, using semantic targets and observable conditions instead of coordinates or fixed delays. Fall back to a lower-level CDP client only when `chrome-devtools-mcp` lacks a needed protocol operation, and to native window capture when CDP cannot observe the final WebGPU output.
