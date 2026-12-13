<h1 align="center">Koharu</h1>

<p align="center">ML-powered manga translator, written in <b>Rust</b>.</p>

> [!NOTE]
> This is a vibe-coded fork of version 0.83.5. 

---

#### Detection and Layout

- [Koharu Layout HighRes](https://huggingface.co/mayocream/koharu-layout-highres)

#### OCR

- [Hayai OCR v2.7 Supernova](https://huggingface.co/JustANormalTinkerer/hayai-ocr-v2.7-supernova)

#### Inpainting

- [LaMa](https://huggingface.co/mayocream/lama-manga)

#### Translation

- OpenAI-compatible endpoints are supported.

### Prerequisites

- [Rust](https://github.com/rust-lang/rust)
- [Bun](https://github.com/oven-sh/bun)
- [Ninja](https://github.com/ninja-build/ninja)
- [LLVM](https://github.com/llvm/llvm-project)

### Building

```bash
bun install
cargo tauri build --bundles nsis
```

The installer is written to `target/release/bundle/nsis`.

If the compile fails try cleaning rust cargo cache. 
```bash
cargo clean
rmdir /s /q "%USERPROFILE%\.cargo\registry\cache"
rmdir /s /q "%USERPROFILE%\.cargo\registry\src"
rmdir /s /q "%USERPROFILE%\.cargo\registry\index"
rmdir /s /q "%USERPROFILE%\.cargo\git"
cargo fetch --locked
```

## License

Copyright 2025-2026 Mayo Takanashi and Koharu contributors.

Koharu is dual-licensed under the [MIT License](LICENSE-MIT) or the
[Apache License, Version 2.0](LICENSE-APACHE), at your option.
