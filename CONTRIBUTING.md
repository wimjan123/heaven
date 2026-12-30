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

Run this before opening a pull request. It checks structure, formatting and clippy, runs every CPU test, and adds the picture tests when something changed that they draw:

```bash
tools/verify
```

Without a Vulkan 1.3 GPU that supports ray queries and mesh shaders, use `tools/verify --cpu`. CI runs the same CPU tests from one build, the handling gate, and what a software card can do. **CI draws no pictures**, so whoever changes the renderer runs `tools/verify --full` on a real card.

## Licensing

By contributing to Heaven Engine, you agree that your contributions will be licensed under the [Apache License, Version 2.0](LICENSE).
