# Engine architecture

Reference for the crate layout, shader search order, and cache/SDK paths in Heaven Engine.

## Workspace crates

[tests/test_architecture.py](../tests/test_architecture.py) checks these dependency boundaries against `cargo metadata`.

| Crate | Owns | Internal dependencies | Unsafe policy |
| --- | --- | --- | --- |
| `heaven-asset` | Binary `.heav` containers (`Blobs`, `Writer`, in-memory `Writer::memory`), raw/packed schemas, live file tracking (`live`, `trail`, `seen`), `App` and path resolution (`home`, `sdk`, `packed`), `Camera`/`Lamp`/`Ripples`, 2D `Stroke`/`Fonts`/`Picture`, checked prop sheets (`Prop`), ground materials (`Ground`) and drawn dents (`Dents`), contacts (`Contact`), and MetaHuman `wrinkles` mapping | None | Allowed (`memmap2`) |
| `heaven-bake` | Asset cooking from raw exports to GPU-ready packs (meshes, CLOD blocks, textures, rigs, hair, cloth, garment fitting, body undress) and JSON material `Translate` | `heaven-asset` | `#![forbid(unsafe_code)]` |
| `heaven-gpu` | Vulkan 1.3 device, allocator, descriptor table, acceleration structures, swapchain (`put` and aspect-preserving `put_fit`), multi-path Slang shader compiler, and optional DLSS Ray Reconstruction bridge | `heaven-asset` | Allowed (FFI/Vulkan) |
| `heaven-anim` | Skeletons, poses, `retarget`, `repair`, locomotion (`walk`, `walk::horizon`, `seat`), whole-body IK (`whole`), hand grasping (`grasp`), what a hand or foot has hold of (`hold`), whom a hand has hold of (`clasp`), somebody whom a vehicle carries (`mount`), the body below the eyes of a player who walks (`own`), joint limits per axis (`anatomy`), where things are while people have them (`prop`), parts that turn or slide (`hinge`), room around fingers (`clear`), numbers about all of that (`handling`), footfalls (`contact`), ground that gives way (`bed`), feet and things that sink into it (`sink`), a body for tests (`mannequin`), somebody before a camera on somebody else (`watched`, and `act` for a whole recording), the outside of a dressed body that its own arms stay out of (`shell`), body mass and inverse-dynamics telemetry (`mass`, `measure_with_mass`), active Featherstone muscle simulation (`muscle`), coupled spacetime trajectory optimization (`spacetime`), secondary `swing`/`keep`/`life` motion, what hangs between somebody's `lips`, `cloth` simulation, and `hair` simulation (`step`, `step_moving`) | `heaven-asset` | `#![forbid(unsafe_code)]` |
| `heaven-tumble` | Loose things that fall, tip, slide and rest, on Rapier. The only crate that knows a physics library | `heaven-asset` | `#![forbid(unsafe_code)]` |
| `heaven-clip` | Motion readers (BVH, glTF, FBX, solved captures, ARKit CSV), clip repair recipes (`Recipe`), content-tracked clip shelf (`Shelf`), director score DSL (`score`), scenes in which people handle things (`scene`), spacetime bridge (`solve`), biomechanical grading gate (`studio`), and the `inspect_take` telemetry exporter | `heaven-asset`, `heaven-anim`, `heaven-bake`, `heaven-tumble` | `#![forbid(unsafe_code)]` |
| `heaven-render` | Frame renderer, `RenderConfig`, material look discovery (`Looks`), lighting, reflections, hair, smoke (`prepare_smoke`), sky/weather, snow in the air (`Flakes`) and on people (`Frame::powder`), water `Ripples`, ground that gives way (`Soft`), flesh that gives way to what it touches (`Flesh`), display LUTs (`Agx`, `Film`), GPU BT.709 NV12 async readbacks (`Readbacks::new_nv12`, `shaders/nv12.slang`), and 2D overlay rendering | `heaven-asset`, `heaven-gpu` | `#![forbid(unsafe_code)]` |
| `heaven-scene` | What stands in a picture: places from JSON (`Place`, `Atlas`), people in their clothes (`Library`, `Dresser`), a solved scene (`Plan`, `Stage`), light of a moment (`Moods`), the hour and the weather (`Climate`), a face that somebody performs live (`Performed`), what a walker bumps into (`Solids`), and what he leaves in soft ground (`Tracks`) | `heaven-asset`, `heaven-anim`, `heaven-bake`, `heaven-clip`, `heaven-gpu`, `heaven-render` | Allowed (`memmap2`) |
| `heaven-game` | The rules of a game without a window: text with choices (`Story`, `Facts`), what plays when (`Play`), walking (`Walker`, `Roam`), somebody who stands in for a player (`StandIn`), menus, saved games, what he leaves behind in every place (`Traces`), sound, and the trait for a vehicle (`ride`) | `heaven-asset`, `heaven-scene` | Allowed (settings of Windows) |
| `heaven-play` | The commands of a game: `play`, `try`, `rehearse`, `sync`, `shot`, `film`, `films` and `place`. A game fills in a `Host` with its folders, vehicles and weather, and calls `run`. Scenes and saved games open in a thread of their own while the window shows a picture that the processor paints (`waits.rs`, `Swapchain::still`), so the card has one queue behind a lock. `play` without the name of a scene opens the game that somebody played last and waits for him behind "Continue"; with a name it begins there. `film`, `play --film` and `films` stream GPU NV12 readbacks through a 4-slot async ring to FFmpeg (NVENC or libx264), default to fast low-VRAM 720p/30fps captures (`--final` for archival 1080p native), and support parallel segment workers (`--jobs N`) and warm multi-clip batches (`films`) | `heaven-asset`, `heaven-game`, `heaven-gpu`, `heaven-render`, `heaven-scene` | Allowed (SDL for gamepads) |
| `heaven-regie` | Native GPU-rendered scene direction workspace built with Rune (`anomalyco/rune`). Drives `heaven-play::Session` + `heaven-render::Readbacks` in-process on a background worker thread, streams RGBA8 frames straight into Rune's `NativeSurface`, plays scene audio in-process via `cpal`, and supports timeline scrubbing, GPU-composited area/range hatching, WASD free-fly camera proposals that each belong to one shot (position, field of view, focus by clicking in the picture, and aperture), local JSON/PNG notes, copying the feedback on the open scene as portable files (instructions plus pictures under `Saved/Regie/Kopie`), and [motion capture](mocap.md) with an iPhone and any browser as camera. A tool: nothing may depend on it | `heaven-asset`, `heaven-clip`, `heaven-game`, `heaven-gpu`, `heaven-play`, `heaven-render`, `heaven-scene` | `#![forbid(unsafe_code)]` |
| `heaven-bench` | Close-up benchmarks and quality gates for hands, props and ground. No other crate may depend on it | `heaven-asset`, `heaven-anim`, `heaven-clip`, `heaven-gpu`, `heaven-render` | `#![forbid(unsafe_code)]` |

## Focused checks

Run these from the repository root. In a fresh worktree without `target/`, run `tools/warm-target seed` once first so Cargo reuses cached dependencies. Regie's tests use a mock render backend and temporary scene folders.

| Area | Start here | Focused command |
| --- | --- | --- |
| Fix anchors, Git history and clipboard formats | [fixes.rs](../crates/heaven-regie/src/fixes.rs) | `cargo test -p heaven-regie --lib fixes::` |
| Fix navigation, replies, bulk delete and failed saves | [app/notes.rs](../crates/heaven-regie/src/app/notes.rs), [app/review.rs](../crates/heaven-regie/src/app/review.rs), [view/feedback.rs](../crates/heaven-regie/src/view/feedback.rs), [note files](../crates/heaven-regie/src/model.rs), [failure cases](../crates/heaven-regie/src/tests/review.rs) | `cargo test -p heaven-regie --lib -- fix review delete` |
| Playback, camera, mocap and progressive rendering | [app state](../crates/heaven-regie/src/app.rs), [app/camera.rs](../crates/heaven-regie/src/app/camera.rs), [app/input.rs](../crates/heaven-regie/src/app/input.rs), [app/mocap.rs](../crates/heaven-regie/src/app/mocap.rs), [worker](../crates/heaven-regie/src/engine.rs), [views](../crates/heaven-regie/src/view.rs) (`camera`, `mocap`, `timeline`) | `cargo test -p heaven-regie --lib` |
| Look shaders, `kinds.slang` and shader paths (CPU) | [looks.rs](../crates/heaven-render/src/looks.rs), [config.rs](../crates/heaven-render/src/config.rs), [shader.rs](../crates/heaven-gpu/src/shader.rs) | `HEAVEN_NO_CARD=1 cargo test -p heaven-render --lib looks:: && cargo test -p heaven-gpu --lib shader::` |
| Material repaints and temporal history (GPU) | [repaint.md](repaint.md), [repaint.slang](../shaders/repaint.slang), [light.rs](../crates/heaven-render/tests/light.rs) | `HEAVEN_PRUNE_KINDS=1 cargo test -p heaven-render --test light repaint_ -- --test-threads=1` |
| Hand-prop metrics, palm grips and benchmark gate | [handling.rs](../crates/heaven-anim/src/handling.rs), [fingers.rs](../crates/heaven-clip/src/scene/fingers.rs), [gate.rs](../crates/heaven-bench/src/gate.rs) | `cargo nextest run -p heaven-anim --test handling && cargo nextest run -p heaven-clip --test palms --test holds && cargo run -q -p heaven-bench -- gate` |
| Scene cache validity and soft ground | [stage construction](../crates/heaven-scene/src/stage.rs), [stage/ground.rs](../crates/heaven-scene/src/stage/ground.rs), [cache policy](../crates/heaven-scene/src/lib.rs), [plan inputs](../crates/heaven-scene/src/plan.rs) | `cargo test -p heaven-scene --lib -- cache motion_sig` |
| Body tracking and live performance | [live poses](../crates/heaven-anim/src/watched.rs), [recordings](../crates/heaven-anim/src/acted.rs), [body surface](../crates/heaven-anim/src/shell.rs), [stage/perform.rs](../crates/heaven-scene/src/stage/perform.rs) | `cargo test -p heaven-anim --lib -- watched:: acted:: shell::` |
| Recording sync and video frames | [sound.py](../tools/mocap/sound.py), [watch.py](../tools/mocap/watch.py) | `python3 -m unittest tools.mocap.test_sound tools.mocap.test_watch` |

The [motion solver tests](../tools/mocap/test_solve.py) run separately with NumPy and Torch using `python3 -m unittest tools.mocap.test_solve`. The [recording guide](mocap.md) covers the models needed to process actual footage.

## Shader search paths and material looks

Each material kind is a Slang file under `shaders/looks/` defining a struct implementing `ILook`.

1. `Looks::read_all` scans `looks/*.slang` across `[extra_shaders..., shaders]` so higher-priority game overlays can add new looks or override built-in looks by file stem.
2. `Renderer::with_config` writes the generated switch module `kinds.slang` into a writable directory under `heaven_asset::home()/shaders/gen/<hash>/`. Engine shader directories stay read-only.
3. `Shaders::with_paths` passes `[generated_dir, extra_shaders..., shaders]` to both the in-process Slang compiler and the `slangc` fallback. Look imports from `kinds.slang` and custom modules imported by game looks resolve across `extra_shaders` before `shaders`; sibling imports inside core engine shaders resolve from `shaders/` first (matching Slang's import order).
4. `Renderer::refresh` watches every directory in that search list and recompiles changed passes live.
5. The large shaders (`gather`, `shade`, veils and glass) are compiled with every look, in a checkout as in a packed game. So one build serves all scenes, whatever the order in which somebody visits them, and pictures and timings come from the shaders that ship. `HEAVEN_PRUNE_KINDS=1` compiles in only the kinds of materials that were loaded so far for the unsplit passes (`Own`'s split passes stay unpruned). That builds faster for whoever edits one look, but every kind that joins them builds these shaders again and holds up the picture. A packed game ignores it. `HEAVEN_TIMES=1` prints each build.

## Cache and SDK path precedence

All runtime path helpers live in [crates/heaven-asset/src/home.rs](../crates/heaven-asset/src/home.rs).

### Working cache directory (`heaven_asset::home`)

1. Packaged build: `<exe_dir>/game/home` when `<exe_dir>/game/pack.json` exists.
2. Application-specific environment variable configured in `App::home_env`, when non-empty.
3. `HEAVEN_HOME`, when non-empty.
4. Default: `<cache_root>/<app.id>/heaven` (`$XDG_CACHE_HOME` or `~/.cache` on Unix, `%LOCALAPPDATA%` on Windows).

### SDK directory (`heaven_asset::sdk`)

1. Packaged build: `<exe_dir>/game/home/sdk`.
2. `HEAVEN_SDK`, when non-empty.
3. `$HEAVEN_HOME/sdk`, when non-empty.
4. Default: `<cache_root>/heaven-engine/sdk` (shared across games on one machine, unaffected by `App::home_env`).

[crates/heaven-gpu/build.rs](../crates/heaven-gpu/build.rs) and [tools/setup.py](../tools/setup.py) follow the exact same SDK precedence (steps 2 through 4).

## Physics and procedural motion pipeline

Runtime physics and procedural animation stay in pure, `#![forbid(unsafe_code)]` Rust across `heaven-anim` and `heaven-clip`:

1. **Mass and inverse-dynamics metrics (`mass`, `measure_with_mass`):** `BodyMass` builds a 16-segment anthropometric inertia model (de Leva 1996) on any `Human`. `BodyMass::inverse_dynamics_residual` streams over a sliding `O(reach)` window to compute unexplained hip `ghost_force`, `ghost_torque`, and Zero-Moment Point (`zmp_out`) excursion over ground-foot contacts.
2. **Predictive locomotion (`walk::horizon`):** `Walker::step_with_future` previews up to 2 seconds of upcoming heading, velocity, and terrain height changes so lean, yaw lead, braking, and step bias anticipate turns and stops with zero per-frame heap allocations.
3. **Active muscle layer (`muscle`):** `MuscleLayer::step` runs a 480 Hz Featherstone articulated-body solver with implicit torque-limited Stable PD actuators on fixed stack buffers (`physicalize` bakes a full `Take`). In `Recipe::make`, optional `physicalize` always runs before `repair::plant` so standing feet stay locked.
4. **Director score and spacetime solver (`score`, `spacetime`, `solve`):** `Score` compiles JSON or Rust beat sheets (gaze-first cues, contacts, prop mass and expected-vs-actual surprise loads, targets, style profiles) into a kinematic seed with smooth foot-swing arcs between steps. `spacetime::solve` (`solve_score`) optimizes the whole timeline via an `O(N)` banded solver for CoM/ZMP balance, anticipation, and recoil.
5. **Grading and offline inspection (`studio`, `inspect_take`, `motion_preview.py`):** `studio::grade_take` and `studio::compare_takes` evaluate takes against `GradeThresholds` or compute raw-vs-tracked deltas. Run `cargo run -p heaven-clip --example inspect_take -- --score <file.json> --solve --output trace.json` and pass the JSON to `tools/motion_preview.py` for 3-angle (Front, Side, 3/4) contact sheets and MP4 previews with live CoM, ZMP, and ghost-force HUD overlays.
6. **Scenes with things in them (`heaven_clip::scene`):** `play` solves everybody's balance first, then places the feet. On soft ground, feet and fallen things go down into their own prints before the hands reach for what they hold. For each hold: whoever holds the other thing, the path of the thing (straight out of its slot first), and then whoever takes it. A hand that does not get there asks the balance for another place to stand. After that come hands that have somebody (`holds`): whoever is held moves first, and whoever holds leans as far as the arm needs. What is let go falls in `heaven-tumble`, the only crate with a physics library (Rapier), and may be asked to end exactly somewhere. Everything that touched the ground comes out as a `Contact`, which `heaven_anim::bed` turns into prints, rims, crumbs and dust. At the end `heaven_anim::handling` measures the bones and things themselves, and `play` returns an error for whatever is beyond a limit. See [using-as-engine.md](using-as-engine.md) and [handling.md](handling.md).

7. **Loose bodies and handovers** in `heaven-clip` use `release`. Call `Bake::prepare` with the original tracks, shape loader, frame rate and scene origin. Call `settle` once per location with static triangles, temporary obstacles and posed people. `finish` returns the changed tracks. A release inherits its source velocity and a pickup begins at the simulated resting pose.
8. **Motion checks** in `continuity` compare both ends and a third point across frames. A sudden change of velocity can be explained by a solver trajectory only when it matches all three poses and stays continuous at 240 Hz.

Offline authoring tools in `tools/heaven_motion` calculate balance, support, hinges, hanging loads, release windows and coupled impacts. Put the engine's `tools` directory on the Python path to import `heaven_motion`. NumPy is needed for arrays, SciPy and MuJoCo only for articulated simulation. Keep scene cues, geometry, material choices and equipment definitions in the consumer. Include the package sources in the cache key for baked tracks.

The `sheet` module in `heaven-clip` simulates flexible props. Bind its sampled poses to a prop with a `flex` filename beside the plan. The scene uses the existing skinning pass for playback.

## Shared assets and tools

* `assets/agx.heav` and `assets/film.heav` are 48x48x48 display colour LUTs generated by [tools/agx.py](../tools/agx.py) and [tools/film.py](../tools/film.py).
* `assets/translate.json` holds generic Unreal Engine, MetaHuman, and `/Heaven/Cloth/*` parent translation rules. Games extend it with `Translate::extend` or `Translate::read_all`.
* `assets/grounds.json` says what snow, sand, mud and other soft ground is made of. A game adds its own with `Grounds::open`.
* Developer tools under `tools/`: [setup.py](../tools/setup.py) (Slang/DLSS SDK setup), [player.py](../tools/player.py) (plays a game with real keys, a mouse and a controller on a desk that nobody sees, with `play --tells`), [check.py](../tools/check.py) (architecture, doc, formatting, tool tests, and `--clippy`), [motion_preview.py](../tools/motion_preview.py) (3-angle motion contact sheet and MP4 renderer), [blind.py](../tools/blind.py) and [pair.py](../tools/pair.py) (A/B render comparison helpers), and [tidy.py](../tools/tidy.py) (cache cleanup).
* `heaven-bench` shows and measures scenes in which people handle things, and its gate says whether one got worse: [handling.md](handling.md).
* Crate diagnostic examples: `cargo run -p heaven-clip --example inspect_take` (motion trace/physics telemetry exporter), `cargo run -p heaven-bake --example hair` (hairstyle bake profiler), and `cargo run --release -p heaven-bake --example weigh` (map CLOD block memory and triangle budget profiler).
