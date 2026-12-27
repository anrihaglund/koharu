# Koharu

Windows desktop app for translating manga pages from Japanese to English: text detection, OCR, translation, inpainting and typesetting, with PNG, PSD and CBZ export. A fork of [koharu-rs/koharu](https://github.com/koharu-rs/koharu).

## Build (Windows 10 1809 or later, x64)

In the repository folder, in PowerShell:

```powershell
powershell -ExecutionPolicy Bypass -File .\deps.ps1
```

This installs or updates everything needed to build. It asks for administrator rights; allow roughly 40 GB of disk space for the tools and a full build. Then open a **new** terminal, close Koharu if it is running, and run:

```powershell
.\test.bat
```

This runs all the checks and builds `target\release\koharu.exe`. It can rewrite files (formatting and generated bindings), but never commits.

| Option  | Effect |
| ------- | ------ |
| `quick` | Skips the audits and the release build |
| `prune` | After a fully passing run, deletes what it did not use from `target\` |
| `nopause` | Does not wait for a key at the end |

To build the installer (in `target\release\bundle\nsis`):

```powershell
cargo tauri build --bundles nsis
```

## Use

- Runtime packages download in the background on first launch, and model weights on first use of each model. The activity card shows the progress.
- Translation needs an OpenAI-compatible server. The default address is `http://127.0.0.1:1337/v1`; change it in **Settings → Pipeline**, then pick a model in the processing selector above the canvas.
- NVIDIA (CUDA) and AMD (ROCm) GPUs are used when supported; otherwise models run on the CPU. See [hardware and runtimes](packages/docs/en/hardware.mdx).

More in [the docs](packages/docs/en) (`bun run docs` previews them). Developers: see [HANDOFF.md](HANDOFF.md) and [AGENTS.md](AGENTS.md).
