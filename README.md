<img src="assets/icon.svg" width="64" height="64" alt="">

# Heaven Engine

Heaven Engine is a Rust and Slang real-time 3D engine targeting Vulkan 1.3 with ray queries, mesh shaders, skeletal and cloth animation, MetaHuman face rigs, and optional NVIDIA DLSS Ray Reconstruction.

Other repositories depend on the [workspace crates](docs/architecture.md#workspace-crates) directly over Git or local paths without copying engine source files.

## Quick start on Linux

Requirements: stable Rust (edition 2024), Python 3.12 or newer, C and C++ compilers (`cc`, `c++`), and a Vulkan 1.3 GPU supporting ray queries and mesh shaders. Optional DLSS builds also need Vulkan C headers (`vulkan/vulkan.h`).

Prepare the Slang shader compiler (and optional DLSS files):

```bash
python3 tools/setup.py --no-dlss
python3 tools/setup.py --check --no-dlss
```

Add `--dlss` instead of `--no-dlss` on an NVIDIA RTX machine with Vulkan C headers installed. Pass `--windows` for cross-compilation tools or `--extras` for `sccache`, `cargo-nextest`, and Arch Vulkan validation layers.

Run the quick checks while editing. Before committing, run the workspace verification from the repository root.

```bash
python3 tools/check.py
tools/verify
```

The quick checks cover architecture, documentation, Python tools and Rust formatting. NumPy enables the balance and motion capture tests. Video tests also use FFmpeg and ffprobe. See [focused checks by area](docs/architecture.md#focused-checks) for shorter feedback loops.

`tools/verify` adds Clippy and CPU tests. It automatically runs the handling benchmark gate for motion/handling/benchmark changes and GPU tests for changes to the renderer or its dependencies, scenes, assets and shaders (or when there are no changes or no merge base with `origin/master`). Use `--needs-gpu` / `--needs-handling` to inspect decisions, `--full` to force both, `--handling` or `--gpu` for one suite, or `--cpu` on a headless machine.

Inspect a motion clip or `Score` JSON offline from three camera angles with live CoM, ZMP, and ghost-force telemetry:

```bash
cargo run -p heaven-clip --example inspect_take -- --score-crate 2 25 --solve --output trace.json
python3 tools/motion_preview.py trace.json --sheet sheet.png
```

To run just the GPU suites, unset `HEAVEN_NO_CARD` and run `tools/verify --gpu`. Setting `HEAVEN_NO_CARD=1` skips GPU tests even with `--full` or `--gpu`.

## Documentation

* [Using Heaven Engine in another repo](docs/using-as-engine.md) covers Cargo dependencies, `App` identity, `RenderConfig`, custom game look shaders, overlay fonts, and layered material translation.
* [Scene files](docs/scenes.md) has every field of a scene in which people take, hand over, open and drop things.
* [Hands, props and ground](docs/handling.md) shows how to look at such a scene, what the numbers mean and what is known not to work.
* [Engine architecture](docs/architecture.md) is the reference for workspace crates, dependency rules, shader search paths, and cache/SDK path precedence.
* [Agent guide](AGENTS.md) lists repo guardrails and verification commands.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for architecture rules, verification commands, and pull request guidelines. To report a security vulnerability, see [SECURITY.md](SECURITY.md).

## License

Licensed under the [Apache License, Version 2.0](LICENSE). See [NOTICE](NOTICE) for third-party notices, including Epic Games' OpenRigLogic ([MIT](crates/heaven-anim/LICENSE-OpenRigLogic)), Blender Cycles melanin constants (Apache-2.0), DejaVu test fonts, and ACES 1.3.
