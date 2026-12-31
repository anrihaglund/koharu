# koharu

`koharu` is Koharu's native composition package. It owns process startup,
diagnostics, Tauri build integration, and application configuration.

## Application boundary

```text
React + koharu-canvas (WASM)
  | direct Tauri commands
  | typed IPC channels
  v
koharu-app
  | Tauri-managed project, canvas, pipeline, jobs, and channel state
  +-> koharu-scene
  +-> koharu-pipeline
  +-> koharu-desktop -> koharu-renderer -> koharu-rasterizer
  +-> koharu-psd

koharu -> koharu-app
```

Every operation has a named Tauri command. Commands that edit the project name
the pages or entities they change; a transform commit also names the revision it
was previewed on.

Native updates do not share an event envelope. `subscribe` binds independent
typed channels for the open project, canvas state, jobs, downloads, and
resource telemetry. Tauri state is the only
application state container.

Thumbnails are read with `get_thumbnail`; the frontend creates a temporary
object URL from the returned bytes. There is no custom URI scheme or resource
protocol.

## Generated bindings

Rust command signatures and data types are authoritative:

```powershell
cargo run -p koharu-app --bin generate
```

Focused validation:

```powershell
cargo check -p koharu -p koharu-app -p koharu-desktop
bun x tsc --noEmit -p packages/koharu/tsconfig.json
cd packages/koharu
bun run test
```
