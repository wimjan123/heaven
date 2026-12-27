# Contributing to Heaven Engine

Contributions are welcome. Heaven Engine is designed as a standalone, game-agnostic Rust and Slang engine shared across projects.

## Setup

Install stable Rust (edition 2024), Python 3.12+, and a C/C++ toolchain (`cc`, `c++`), then prepare the local Slang SDK:

```bash
python3 tools/setup.py --no-dlss
python3 tools/setup.py --check --no-dlss
```

Use `--dlss` instead of `--no-dlss` on an NVIDIA RTX Linux machine with Vulkan C headers installed.

## Rules

- Keep the repository completely game-agnostic. Parameterize game-specific settings through `heaven_asset::App`, `heaven_render::RenderConfig`, `heaven_asset::Fonts`, and `heaven_bake::Translate`.
- Follow the crate layering enforced by [tests/test_architecture.py](tests/test_architecture.py) and documented in [docs/architecture.md](docs/architecture.md).
- Keep `#![forbid(unsafe_code)]` on every crate except `heaven-asset` and `heaven-gpu`, and inherit `[lints] workspace = true` in every crate manifest.
- Never mutate `shaders/` at runtime; generated shader files belong under `heaven_asset::home()`.
- Keep the Slang version synchronized across `tools/setup.py`, `crates/heaven-gpu/build.rs`, and `crates/heaven-gpu/src/shader.rs`.

## Verification

Run these checks before opening a pull request:

```bash
python3 tools/check.py --clippy
cargo test --workspace --lib
cargo test -p heaven-asset -p heaven-bake -p heaven-anim -p heaven-clip -p heaven-tumble -p heaven-bench
```

If you have a Vulkan 1.3 GPU supporting ray queries and mesh shaders, also run:

```bash
cargo test -p heaven-gpu --tests -- --test-threads=1
cargo test -p heaven-render --tests -- --test-threads=1
```

## Licensing

By contributing to Heaven Engine, you agree that your contributions will be licensed under the [Apache License, Version 2.0](LICENSE).
