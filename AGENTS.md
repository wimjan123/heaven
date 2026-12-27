# Heaven Engine

Standalone Rust and Slang engine shared across multiple games. Keep this repository completely game-agnostic.

## Read first

| Topic | File |
| --- | --- |
| Crate layering, shader pipeline, path precedence | [docs/architecture.md](docs/architecture.md) |
| Integrating from another game repository | [docs/using-as-engine.md](docs/using-as-engine.md) |
| Every field of a scene in which people handle things | [docs/scenes.md](docs/scenes.md) |
| Looking at and measuring hands, props and ground, and the gate for them | [docs/handling.md](docs/handling.md) |
| Structural guardrails enforced by `tools/check.py` | [tests/test_architecture.py](tests/test_architecture.py) |

## Rules for changes

* Keep game-specific names, character names, font filenames, asset paths, and `/Game/...` translation rules out of this repository. Parameterize through `heaven_asset::App`, `heaven_render::RenderConfig`, `heaven_asset::Fonts`, and `heaven_bake::Translate`.
* List private names in the untracked `.private-names`, one on each line, and `tools/check.py` keeps them out of tracked files.
* Never mutate `shaders/` at runtime. Generated `kinds.slang` belongs in a writable directory under `heaven_asset::home()`, so consumers using Cargo Git dependencies can keep engine trees read-only.
* Keep the Slang version synchronized across `tools/setup.py`, `crates/heaven-gpu/build.rs`, and `crates/heaven-gpu/src/shader.rs`.
* Keep `#![forbid(unsafe_code)]` on every crate except `heaven-asset` and `heaven-gpu`, and preserve `[lints] workspace = true` in every crate manifest.
* Gate optional external-export comparison tests with `#[ignore]` and `HEAVEN_TEST_EXPORTS`, and keep default tests self-contained.

## Verification

Run before committing or opening a PR:

```bash
python3 tools/check.py --clippy
cargo test --workspace --lib
cargo test -p heaven-asset -p heaven-bake -p heaven-anim -p heaven-clip -p heaven-tumble -p heaven-bench
```

When a Vulkan 1.3 ray-query GPU is available, also run:

```bash
cargo test -p heaven-gpu --tests -- --test-threads=1
cargo test -p heaven-render --tests -- --test-threads=1
```

## Merge rule

Work on a task branch and open a pull request to `master`. It is merged once the full verification above is green and somebody other than the author, or a different model, has reviewed it without blocking findings.
