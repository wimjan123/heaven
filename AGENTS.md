# Heaven Engine

Standalone Rust and Slang engine shared across multiple games. Keep this repository completely game-agnostic.

## Read first

| Topic | File |
| --- | --- |
| Crate layering, focused test commands, shader pipeline, path precedence | [docs/architecture.md](docs/architecture.md) |
| Integrating from another game repository | [docs/using-as-engine.md](docs/using-as-engine.md) |
| Material repaints and prepared cuts | [docs/repaint.md](docs/repaint.md), [docs/prepared-cut.md](docs/prepared-cut.md) |
| Scene files, handling metrics, and benchmark gate | [docs/scenes.md](docs/scenes.md), [docs/handling.md](docs/handling.md) |
| Recording a face and a body in Regie | [docs/mocap.md](docs/mocap.md) |
| Structural guardrails enforced by `tools/check.py` | [tests/test_architecture.py](tests/test_architecture.py) |

## Rules for changes

* Keep game-specific names, character names, font filenames, asset paths, and `/Game/...` translation rules out of this repository. Parameterize through `heaven_asset::App`, `heaven_render::RenderConfig`, `heaven_asset::Fonts`, and `heaven_bake::Translate`.
* List private names in the untracked `.private-names`, one on each line, and `tools/check.py` keeps them out of tracked files.
* Never mutate `shaders/` at runtime. Generated `kinds.slang` belongs in a writable directory under `heaven_asset::home()`, so consumers using Cargo Git dependencies can keep engine trees read-only.
* Keep the Slang version synchronized across `tools/setup.py`, `crates/heaven-gpu/build.rs`, and `crates/heaven-gpu/src/shader.rs`.
* Keep `#![forbid(unsafe_code)]` on every pure crate (`PURE_CRATES` in [tests/test_architecture.py](tests/test_architecture.py); unsafe is allowed only in `heaven-asset`, `heaven-gpu`, `heaven-scene`, `heaven-game`, and `heaven-play`), and preserve `[lints] workspace = true` in every crate manifest.
* Gate optional external-export comparison tests with `#[ignore]` and `HEAVEN_TEST_EXPORTS`, and keep default tests self-contained. Such a test fails when its files are missing, and never passes without having looked.

## Verification

In a fresh worktree without `target/`, run `tools/warm-target seed` (~0.4 s) before running targeted `cargo` commands so dependencies come from the local warm cache. See [focused checks](docs/architecture.md#focused-checks) for fast subsystem commands.

Run before committing or opening a PR:

```bash
tools/verify
```

`tools/verify` seeds `target/`, runs `tools/check.py --clippy`, runs all workspace CPU tests (via `cargo-nextest` when installed), and automatically runs the Vulkan GPU suites (`heaven-gpu`, `heaven-render`, `heaven-scene`, `heaven-bench::picture`) unless every changed file is strictly under `docs/`, `tests/`, `.github/`, `README.md`, `AGENTS.md`, `tools/` (except `tools/verify`), or `crates/heaven-{game,play,regie}/`. Pass `--full` to force GPU suites, `--gpu` for GPU only, or `--cpu` on machines without a Vulkan 1.3 ray-query GPU. When changing handling, motion, or benchmarks, also run `cargo run -q -p heaven-bench -- gate` (required in CI).

## Merge rule

Work on a task branch and open a pull request to `master`. It is merged once the full verification above is green and somebody other than the author, or a different model, has reviewed it without blocking findings.
