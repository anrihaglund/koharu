<h1 align="center">Koharu</h1>

<p align="center">ML-powered manga translator, written in <b>Rust</b>.</p>

> [!NOTE]
> This is a vibe-coded fork of Koharu version 0.83.5. 

---

#### Detection and Layout

- [Koharu Layout HighRes](https://huggingface.co/mayocream/koharu-layout-highres)

#### OCR

- [Hayai OCR v2.7 Supernova](https://huggingface.co/JustANormalTinkerer/hayai-ocr-v2.7-supernova)

#### Inpainting

- [LaMa](https://huggingface.co/mayocream/lama-manga)

#### OpenAI-Compatible Providers

- OpenAI-compatible endpoints are supported.

### Prerequisites

- [Rust](https://www.rust-lang.org/tools/install) 1.97.1 or later (Rust 2024 edition)
- [Bun](https://bun.sh/) 1.3.14 or later
- [LLVM](https://llvm.org/) 22.1.8 or later

### Building the app

```bash
bun install
cargo tauri build --bundles nsis
```

The installer is written to `target/release/bundle/nsis`.

## License

Copyright 2025-2026 Mayo Takanashi and Koharu contributors.

Koharu is dual-licensed under the [MIT License](LICENSE-MIT) or the
[Apache License, Version 2.0](LICENSE-APACHE), at your option.
