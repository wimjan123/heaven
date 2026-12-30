# Using Heaven Engine in another repo

This guide shows how to consume Heaven Engine from a separate game repository without copying engine crates or patching engine files.

## 1. Add Cargo dependencies

Add the crates you need from a local checkout or Git URL in your game's `Cargo.toml`:

```toml
[dependencies]
heaven-asset = { git = "https://github.com/wimjan123/heaven" }
heaven-bake = { git = "https://github.com/wimjan123/heaven" }
heaven-gpu = { git = "https://github.com/wimjan123/heaven" }
heaven-anim = { git = "https://github.com/wimjan123/heaven" }
heaven-clip = { git = "https://github.com/wimjan123/heaven" }
heaven-render = { git = "https://github.com/wimjan123/heaven" }
```

Cargo fetches `heaven-tumble` along with `heaven-clip`. Name it as well only when your game lets things fall by itself.

Use `{ path = "../heaven/crates/heaven-render" }` instead of `git` when iterating on the engine locally.

Cargo ignores `[profile.*]` blocks in dependency workspaces. Add optimization overrides in your game's root `Cargo.toml` so hair/cloth baking and simulation stay fast in `dev` builds:

```toml
[profile.dev.package.heaven-anim]
opt-level = 3

[profile.dev.package.heaven-bake]
opt-level = 3
```

## 2. Prepare the Slang SDK once per machine

Run `setup.py` from a `heaven` checkout (or point `HEAVEN_SDK` at an existing SDK folder):

```bash
python3 path/to/heaven/tools/setup.py --no-dlss
```

Add `--dlss` on an NVIDIA RTX Linux machine that has Vulkan C headers (`vulkan/vulkan.h`) installed. By default, every game on the machine shares `~/.cache/heaven-engine/sdk`.

A build that finds no DLSS files goes on without them and does not say so, and the pictures then settle differently. Print `renderer.settles()` after the first traced picture: it names what settles them, and why DLSS is missing.

## 3. Configure application identity at startup

Call `heaven_asset::configure` once before opening the GPU or `heaven_bake::Store`:

```rust
use heaven_asset::App;

heaven_asset::configure(
	App::new("my-game", "My Game")
		.with_home_env("MYGAME_HOME")
		.with_dlss_project_id("00000000-0000-0000-0000-000000000000"),
);
```

This sets the Vulkan application name, the NVIDIA NGX project ID, the per-game cache folder (`~/.cache/my-game/heaven`, or `$MYGAME_HOME` when set), and the sealed worn-garment temp directory. Setting `MYGAME_HOME` keeps the shared SDK lookup at `HEAVEN_SDK`, `$HEAVEN_HOME/sdk`, or `~/.cache/heaven-engine/sdk`.

## 4. Create the GPU and renderer with `RenderConfig`

`RenderConfig::new` automatically locates the engine's bundled `shaders/` and `assets/` LUTs from the crate checkout. Add your own game look directory and fonts without editing `heaven-engine`:

```rust
use std::path::Path;
use heaven_asset::Fonts;
use heaven_gpu::Gpu;
use heaven_render::{Quality, RenderConfig, Renderer, Settle};

let mut gpu = Gpu::new(None)?;
let fonts = Fonts::open_in(Path::new("assets/fonts"), "Body.ttf", "Display.ttf")?;
let config = RenderConfig::new([1920, 1080], Settle::Network(Quality::Quality))
	.with_extra_shaders("shaders")
	.with_fonts(fonts);
let mut renderer = Renderer::with_config(&mut gpu, config)?;
```

Omit `.with_fonts(...)` if you do not draw 2D text overlays. Every directory passed to `.with_extra_shaders(...)` must exist.

`RenderConfig::new` defaults to `engine_shaders_dir()` and `engine_assets_dir()`, which point into the Cargo checkout (`CARGO_MANIFEST_DIR`). For packaged or redistributed game builds that run outside the build machine, ship the `shaders/` and `assets/` directories alongside your binary and pass them with `.with_shaders(...)` and `.with_assets(...)`.

## Draw 2D graphics

`Frame::words` is a list of `Stroke`s, the first one at the bottom. Everything is plain data in pixels from the upper left corner, so a consumer can lay out a whole screen on the CPU and test that without a card.

```rust
use glam::Vec2;
use heaven_render::{Blending, Border, Fill, Fonts, Frame, Picture, Place, Rect, Stroke};

let mut fonts = Fonts::empty();
let title = fonts.add(std::fs::read("assets/Title.ttf")?)?;
let line = fonts.line("Results", title, 48.0, 0.0); // width, ascent, descent and leading in pixels
renderer.wear_fonts(fonts.clone()); // shares the font files
let rect = Rect::new(Vec2::splat(20.0), Vec2::new(420.0, 180.0));
let at = rect.middle() + Vec2::new(-line.wide / 2.0, (line.ascent - line.descent) / 2.0);

let photo = Picture::new(size, &rgba)?; // straight alpha input, generates all mip levels on the CPU
let photo = renderer.image(&gpu, &photo)?; // queued for upload

let frame = Frame {
	words: vec![
		Stroke::Card { rect, radii: [12.0; 4], fill: Fill::image(photo), border: Some(Border { wide: 2.0, ink: [1.0; 4] }) },
		Stroke::Group {
			place: Place::turned(rect.middle(), 0.1, Vec2::splat(1.2)),
			strokes: vec![Stroke::Write { text: "Results".into(), font: title, em: 48.0, at, apart: 0.0, ink: [1.0; 4] }],
		},
	],
	blending: Blending::Light,
	..Default::default()
};
```

* A `Stroke::Group` moves, turns, scales, fades and clips what is in it. Groups nest. The clip uses local coordinates. Opacity multiplies each stroke. To fade a stack as one image, draw it into a canvas first. Both `Place::moved` and `Stroke::Write::at` accept fractional pixels. Legacy `Stroke::Text` still rounds its baseline origin.
* `Fonts::add` takes a font at any time and measures its exact advances. The two `Hand` fonts keep their extra 0.0098 em behind each letter. `Fonts::fall_back` names the font for letters that another one lacks. Use `Fonts::shape` for positioned glyphs with face IDs. After adding fonts or changing the fallback, call `renderer.wear_fonts(fonts.clone())` to update the renderer.
* `Blending::Screen`, the default, mixes in the numbers of the screen. `Blending::Light` mixes as light, using an sRGB attachment. The renderer still returns RGBA8 screen values. GPU timings report the display transform and eyes under `finish` and the overlay separately under `words`.
* `Renderer::canvas` makes an empty picture. Draw into it with `Frame::canvases`, or with `Renderer::draw_canvas` outside of a frame. It always blends as light over nothing, and has mips. Show it with `Fill::Image` in a later canvas or in `words`, or give it a texture name for materials with `Renderer::name_image`.
* Canvas jobs run once, in order, even after a cut. By default each job clears its target to transparent black. A scene in `Frame::canvas_scenes` supplies its own base. Sampling the target of the current job is an error. For feedback, alternate two canvases.
* `Renderer::read_image` waits for the GPU and returns RGBA8 with RGB premultiplied in linear light and then encoded as sRGB. Give pictures and canvases back with `Renderer::drop_image`, which also cancels pending uploads and removes material texture names.

For what strokes cannot do, `Renderer::pass` loads a fragment shader from one of your shader directories and `Stroke::Own` draws it in a rectangle, at its place in the list. `refresh` reloads it like a look.

```hlsl
import stroke;

struct Glass { float4 ink; float soft; }

[shader("vertex")]
Corner vertex(uint corner : SV_VertexID, uint mark : SV_InstanceID) { return corner_of(corner, mark); }

[shader("fragment")]
float4 fragment(Corner corner) : SV_Target
{
	Glass *it = (Glass *)push.data; // the bytes of Stroke::Own::data, in the layout of a C struct
	float2 at = place_of(corner); // from 0 to 1 in the rectangle
	// `share_of` is the edge, the fade and the clip of its groups. `over` takes a colour of the screen and `over_light` one of light.
	return over(it.ink.rgb, share_of(corner) * smoothstep(0, it.soft, at.x));
}
```

The images of the stroke are `textures[push.pictures.x]` up to `.w`, and `NONE` where none was given. The shader receives linear premultiplied RGBA when it samples them. If a supplied image was dropped, the renderer skips the stroke.

### Choose what lies under the strokes

`Renderer::draw(&mut gpu, &frame)` draws the ordered canvas jobs first and the screen last. Choose a `heaven_render::Base` in `Frame::base` each time. The same renderer can alternate between all four.

| Base | Result before `Frame::words` |
| --- | --- |
| `Base::Trace` (default) | The usual traced picture, including the finish and eyes. |
| `Base::Keep` | Exactly those RGBA8 pixels from the latest trace. Opaque black until a trace completes and after every `resize`. |
| `Base::Clear([r, g, b, a])` | One screen-space colour, components from 0 to 1. |
| `Base::Unlit(scene)` | An indexed raster scene with its own camera, shaders and depth. |

Only a trace advances jitter, previous transforms and temporal reconstruction. A clear or unlit picture leaves the saved trace intact. Change `words` while keeping the picture and resume with `Base::Trace`. Set `cut` **on the resumed trace** for a discontinuity. A trace without strokes stays in the output until it would be overwritten, so consecutive bare traces need no extra copy.

The first trace loads its pipelines, LUTs, ray structures and lighting buffers. The first trace requesting `Settle::Network` tries DLSS. Until then `has_network()` is false and `dlss_memory()` is zero. Warm up a traced frame before a time-critical transition. Once loaded, tracing state stays resident for reuse. The engine's Vulkan device requirements still apply.

### Draw an unlit scene on the screen or in a canvas

Supply an indexed triangle list and a Slang file containing `vertex` and `fragment` entries. The file is found through the same shader directories as a stroke pass. The mesh contains exactly the vertex bytes you supply. Here each point is three floats in world space.

```rust
use glam::Mat4;
use heaven_render::{Base, Canvas, Frame, Scene, Unlit};

let points = [[-0.8f32, -0.5, 0.5], [0.8, -0.5, 0.5], [0.0, 0.75, 0.5]];
let mesh = renderer.mesh(&gpu, &points, &[0, 1, 2])?;
let shader = renderer.shader(&gpu, "triangle.slang")?;
let tint = [0.0f32, 0.4, 0.5, 1.0];
let scene = Scene {
    camera: Mat4::IDENTITY,
    clear: [0.0; 4],
    draws: vec![Unlit {
        shader, mesh: Some(mesh), data: bytemuck::bytes_of(&tint).into(), images: [None; 4],
    }],
};
let tile = renderer.canvas(&gpu, [320, 180])?;
let mut frame = Frame {
    base: Base::Unlit(scene.clone()),
    canvases: vec![Canvas { image: tile, strokes: vec![] }],
    canvas_scenes: [(tile, scene)].into(),
    ..Default::default()
};
renderer.draw(&mut gpu, &frame)?;
```

```hlsl
import unlit;

[shader("vertex")]
float4 vertex(uint i : SV_VertexID) : SV_Position
{
    return project(((float3 *)push.vertices)[i]);
}

[shader("fragment")]
float4 fragment() : SV_Target { return *((float4 *)push.data); }
```

* `project` multiplies by the columns of the scene's world-to-clip `Mat4`. Clip Y points up. Depth clears to 0 and passes on greater or equal, with 1 nearest. Every surviving fragment writes depth. Discard transparent holes.
* Draws run in list order with premultiplied linear RGBA over `Scene::clear`. Four coverage samples share pixel shading. The colour resolves into the target's sRGB view before strokes. Colour and depth scratch space is shared across target sizes.
* `push.size` is the current target in pixels. `push.pictures` holds up to four image descriptors or `NONE`. The two addresses `push.vertices` and `push.data` are zero for a missing mesh and empty data, respectively. Match the exact scalar layout and lengths in Rust and Slang. For example, add a per-vertex area number to index a colour table in `data`. Release geometry with `renderer.drop_mesh(mesh)`.
* A draw with `mesh: None` runs three vertices. Return `backdrop(i)` from the vertex entry for full-screen coverage. Its fragment entry can write `out float depth : SV_Depth` to occlude later geometry. See the [depth-writing backdrop](../crates/heaven-render/tests/shaders/backdrop.slang) and [indexed panel](../crates/heaven-render/tests/shaders/panel.slang).
* `canvas_scenes` supplies a base by image ID for jobs in `canvases`. Each job draws its scene, then its strokes, then generates mips. Later jobs and the screen can sample the result. A job cannot sample its own target.

### Stream pictures in place

Allocate once with `renderer.plane(&gpu, size, format)`. Call `update_texture` with tightly packed rows from the top. The last complete update before a draw wins. Each plane keeps its image ID and descriptor until `drop_image`. The renderer reuses staging space after warmup. If you skip an update, the plane retains its contents. New planes start at zero.

```rust
use heaven_render::Plane;

let y = renderer.plane(&gpu, [width, height], Plane::R8)?;
let uv = renderer.plane(&gpu, [width / 2, height / 2], Plane::Rg8)?;
let depth = renderer.plane(&gpu, [width, height], Plane::R16Uint)?;

// Each new, even-sized NV12 picture and its depth buffer
renderer.update_texture(y, y_bytes)?;
renderer.update_texture(uv, interleaved_uv_bytes)?;
renderer.update_texture(depth, bytemuck::cast_slice(depth_u16))?;
```

Pass `[Some(y), Some(uv), Some(depth), None]` as `images`. Read the normalized channels with `textures[push.pictures.x]` and `.y`, and integer depth with `numbers[push.pictures.z].Load(...)`. The shader chooses the colour conversion and maps depth to the camera. `Plane::Rgba8Srgb` also works with `Fill::image` and expects the same premultiplication as a canvas.

### Read finished pictures without waiting

```rust
use heaven_render::Readbacks;

// Once, with room for six pictures up to the screen's pixel count
renderer.readbacks = Readbacks::new(&gpu, renderer.size(), 6)?;

// Each frame, take any completed results before deciding which pictures to request
while let Some(copy) = renderer.readbacks.poll(&gpu) {
    consume(copy.image, copy.size, copy.pixels);
}
frame.readbacks.clear();
if renderer.readbacks.available() >= 2 {
    frame.readbacks.extend([Some(tile), None]);
}
renderer.draw(&mut gpu, &frame)?;
```

A request returns the finished canvas (`Some(id)`) or screen (`None`), including strokes, in request order across frames. Pixels are borrowed RGBA8 rows from the top. Consume them before polling or drawing again. Polling returns `None` immediately if the oldest request is still in flight. Empty request lists record no copies. A batch that exceeds the free slots or their size fails before drawing. Drain and replace the ring to change capacity after a resize. The older `keep_next` and `kept` photo API still excludes strokes.

For zero-copy video capture, install `Readbacks::new_nv12(&gpu, renderer.size(), 4)?` (width divisible by 4, even height). This targets the display output (`None`, `R8G8B8A8_UNORM`); canvases are sRGB and rejected by `check`. The card runs `shaders/nv12.slang` inside the frame submission to write BT.709 limited-range NV12 directly into the readback buffer (2.67x smaller than RGBA8 and no CPU colour conversion). Take owned `ReadbackBuffer`s with `take(&gpu)` or `take_wait(&gpu)`, hand them to an encoder thread without copying, and return them with `recycle(buf)`.

## Add game-specific look shaders

Place custom `ILook` Slang files under `<your_extra_shaders>/looks/<name>.slang`:

```hlsl
import look;

struct Ceramic : ILook
{
	float3 color; // 0.8 0.8 0.8
	float rough; // 0.25

	Surface look(Spot spot)
	{
		Surface surface = Surface.of(spot);
		surface.color = color;
		surface.rough = rough;
		return surface;
	}
}
```

Heaven Engine merges your `looks/` directory with the engine's built-in looks (your looks override built-in stems of the same name), writes `kinds.slang` into your writable cache directory, and hot-reloads changes on `renderer.refresh(&gpu)`. Core engine shaders resolve sibling imports from the engine's `shaders/` directory first, matching Slang's import rules.

## Layer material translation rules

Load the engine's shared Engine, MetaHuman, and `/Heaven/Cloth/*` parent rules first, then layer your game's overrides on top:

```rust
use std::path::Path;
use heaven_bake::Translate;
use heaven_render::engine_assets_dir;

let base = engine_assets_dir().join("translate.json");
let translate = Translate::read_all(&[base.as_path(), Path::new("assets/translate.json")])?;
```

## Optional rendering controls

* [Repaint a material](repaint.md) with `renderer.repaint(id, material)`. The renderer handles local history rejection automatically.
* Set `Frame::refit_each_frame = true` for small casts where moving garments need per-frame ray-geometry refits at all camera distances.
* Set `Frame::next = Some(Next { camera, fades })` to [prepare a cut](prepared-cut.md), so that the first picture of the coming shot is already settled. DLSS only.
* Set `Frame::leaving` for things that the camera has to look through, and let the share glide from 0 to 1 over about half a second. They get lighter as a whole, without the grain of `Frame::fades`, and keep their shadow and the light that they throw back. DLSS only. Elsewhere they show like `fades`. A preparation of `Frame::next` waits while something leaves.
* Call `renderer.prepare_smoke(&gpu)?` during startup to precompile smoke pipelines before a plume becomes visible.
* Set `Fog::dome_horizon = Some([-0.1, 0.065])` when a static `Frame::dome` should fade smoothly into horizon fog while `Frame::outside` is `None`.
* Use `Swapchain::put_fit` to preserve aspect ratio with black bars when the window dimensions differ from the rendered image.
* Use `Writer::memory` in `heaven-asset` to upload procedural meshes directly from memory without writing temporary `.heav` files.
* Use `Hair::step_moving` in `heaven-anim` for characters moving faster than normal walking speed.

## Physics-grounded animation and diagnostics

Heaven Engine provides pure-Rust runtime physics and offline trajectory optimization without requiring motion capture:

* **Predictive walking:** pass upcoming waypoints or velocity steps to `Walker::step_with_future` (`heaven_anim::walk::{FutureStep, HorizonConfig}`) so characters lean into turns, brake early, and adapt to steps ahead.
* **Runtime active muscle layer:** construct `BodyMass::standard(&human)` and `MuscleLayer::new(&human, body, MuscleProfile::neutral())`, then call `layer.step(&human, &target_pose, touches, &ground_fn, dt, &mut out_pose)` each frame (and `layer.apply_impulse(...)` for hits or pushes).
* **Director score to balanced clip:** author or load a `heaven_clip::Score` JSON beat sheet and call `heaven_clip::solve_score(&score, &human)?` to obtain both the kinematic seed and the spacetime-balanced `Take` plus `measure_with_mass` reports.
* **Offline 3-angle visual check:** inspect any `.heav`, `.bvh`, `.glb`, `.gltf`, or `Score` JSON without launching a game window:

```bash
cargo run -p heaven-clip --example inspect_take -- --score my_score.json --solve --studio-grade --output trace.json
python3 tools/motion_preview.py trace.json --sheet sheet.png --video preview.mp4
```

## People who handle things

`heaven_clip::scene::play` takes a scene in words ("her right hand has the rod by its neck, with thumb and index finger, from 2.3 s") and gives back everybody's motion and where every thing is, or an error that says who misses what, when and by how much. It never quietly returns a hand beside a thing.

```rust
use std::path::Path;
use anyhow::Result;
use heaven_anim::Human;
use heaven_clip::scene::{Bodies, Budget, Scene, play};

struct Cast { /* your skeletons */ }

impl Bodies for Cast {
	fn human(&self, who: &str) -> Result<Human> {
		todo!("the Human of the skeleton that plays {who}")
	}
}

let scene = Scene::open(Path::new("scenes/pinch.json"))?;
let played = play(&scene, &Cast { /* .. */ }, &Budget::default())?;
let moment = played.at(second); // every bone and every thing, also between two frames
```

* **Write the scene** with [scenes.md](scenes.md) beside you, which has every field and a whole scene. A thing is a [`Prop`](../crates/heaven-asset/src/prop.rs) with solids, a weight, and named places: `anchors` to hold it by, `slots` for what is in it, `joints` for lids, doors and wheels. Acts point at those names and never at a place in the world, so a hold stays right when somebody stands elsewhere or is taller. What somebody does with the rest of her body is her `Score`.
* **Give each person her own `mouth`** through `Bodies::marks` when a thing goes between her lips.
* **While you still write a scene**, use `Budget::draft()`: it keeps the motion and says in `Played::faults` what is wrong with it. Ship only what plays with `Budget::default()`.
* **Work scenes out beforehand.** It takes about a second for a short scene, so it is not for every frame. `Played::props` keeps a thing relative to the hand, mouth or thing that has it, so breath or another face that your game adds later takes the thing along.
* **Let flesh give way** to what somebody touches, or drawn skin shows through thin walls: real flesh is thicker than the simple shapes that a grip is worked out with. Once for each body, `renderer.flesh(gpu, shape, &cores(&blobs, &lines)?)`, where `lines` has the rest line of every limb bone and nothing for a skull or the small bones of a face. Then in every picture `frame.flesh.push(Flesh { on: thing.id, firm })` with what is within reach, out of `firm(prop, |joint, piece| ..)`, whose places may turn and move and not stretch, and the same list for whatever she wears over that skin. `crates/heaven-bench/src/stage.rs` does all of this.
* **Look at it** with `heaven-bench` and read what the numbers say in [handling.md](handling.md).

### Opening a hand on a vehicle

Each `heaven_anim::mount::Fist` now requires a `shape`. Add `shape: Fist::CLOSED` to existing literals to keep the previous grip.
To release a handle, keep the wrist target and animate `grasp::Shape` towards `Shape::default()`, an open hand.
With `points` off, each finger closes by `grip` plus its own `curl` offset, in thumb, index, middle, ring and little finger order.
Setting the whole fist to `None` also gives up the wrist target. The scene crate re-exports the shape as `heaven_scene::FingerShape`.

### Facing a free hand

A hand target in a score can include `facing`. Give two perpendicular unit vectors on the person's score axes. The first points along the fingers and the second points out of the palm. Both turn with the person. For example, this target raises the right hand to shield a flame.

```json
{
  "part": {"hand": "right"}, "at": [-0.05, -0.3, 1.35],
  "facing": [[0, -0.8, 0.6], [0.6, 0.48, 0.64]],
  "anticipation": 0.8, "follow_through": 0.5
}
```

Omit `facing` to leave the hand's direction unspecified. Overlapping targets on the same hand must agree on `facing`. The wrist can limit the turn. Check the whole reach with `play`, including the approach and return.

## Ground that gives way

Set `Scene::ground` to a material name. `Bodies::material` looks it up in the shared grounds by default. Override it for game materials and pass the same ground to `Played::measure_on`.
For a balanced `Take`, call `heaven_anim::sink::feet` before fitting hands and feed its returned contacts to `Bed`.
For live walking, call `bed.at(second)` and pass `|p| height_of_untouched_ground(p) + bed.high(p)` to `Walker::step` as you add contacts with `bed.press`.

`Played::contacts` has what feet and falling things did to the ground. `heaven_anim::contact::footfalls` makes the same out of any other `Take`, and `heaven_tumble` out of anything that falls.

```rust
use heaven_anim::bed::{Bed, Limit};
use heaven_asset::Grounds;
use heaven_render::{Soft, dust, engine_assets_dir, scatter};

let snow = Grounds::open(&engine_assets_dir().join("grounds.json"))?.find("powder_snow")?;
let mut bed = Bed::new(snow, 0.004).limited(Limit::default()).with(&played.contacts);

// In every picture:
let dents = Arc::new(bed.at(second).clone());
frame.soft.push(Soft::new(1, dents, vec![ground_thing_id]));
bed.grains(second, &|at| height_of_untouched_ground(at), wind, &mut grains);
bed.puffs(second, wind, &mut puffs);
scatter(&mut frame, &grains, clod_shape, picture_height); // the shape is `heaven_render::clod()`
dust(&mut frame, &puffs, color);
```

* `Bed::new` takes the size of its squares: 0.004 m for a close-up, 0.02 m for tracks through a landscape.
* `ground_thing_id` is the `Thing::id` of the ground, as one shape or as blocks. It needs no fine mesh: the renderer lays its own patches where something was pressed. With `Soft::place` the bed lies on something that moves, such as a cushion.
* A game that goes on for hours calls `bed.press(contact)` for what is new and `bed.forget(second)` for what nobody goes back to. Without `limited`, every grain stays for ever.
* The state only depends on the second, so pausing and going back give the same tracks.

## A body for a player who walks

Without this, a player who walks through his own eyes sees no body unless his hands do something. A game asks for one in `BuildData/Game.json`:

```json
{"player": "One", "first": "First", "walk": {"speed": 1.4, "run": 3.2, "room": 0.48, "body": true}}
```

`body` is `false` when it is left out, and then nothing about a picture changes. With it:

* He sees his trunk, legs and feet when he looks down, with what he wears, and his whole shadow has a head. The one in the cast of the scene whose eyes the camera is needs a body there, as for hands that lift something.
* Looking steeply down brings his eyes forward over his feet. The hips and spine bend while the arms swing from the shoulders. The feet stay planted. Aiming and drawing use the same lean. The nod of a step and its sound come when a visible foot lands.
* Each foot stands on the ground that stops him (`heaven_game::walker::ground`), also on a stair and on something that moves.
* Hands of `Handles::hands` come out of the swing of his arms by their `much`, and go back into it. Staged hands keep the staged body, and his legs walk on below it unless they are at something that has its place. A `Ride` that `mounts` him has him as before, and while its `much` is below 1 he comes from how he stood.
* Between a directed shot and his own eyes his body takes as long as the `glide` of the plan and at most 0.45 seconds. With a `glide` of 0, and after every cut, it is there at once.

Set `walk.recordings` to `false` for a game with no locomotion clips. The engine then generates a gait for the player's skeleton without opening any clips. In a loop of your own, call `stage.embodies(None)` for that gait.

A ride can position the player's hands on equipment while he still walks. Return `true` from `Ride::bends_on_foot` if his back can bend freely then. Give his mount the upright eye position. `Game::mounts` applies the lean to his eyes, hips and chest, leaving the grip and sole targets in place. Once the ride takes his view the lean eases out.

**Recordings.** By default, how he goes comes from `BuildData/Motion/moves.json`, the file that `heaven_clip::moves` reads, fitted to him when his first scene opens. For a crouch, a jump and a climb with recordings of their own, name him under `own` in that file and have the clips of `Motion/leaps.json`:

```json
{"own": {"One": {"walk": "/Game/Clips/A_Walk", "hands": [0.3, 0.6]}}}
```

The name is that of his character, so `One` for `/Game/Cast/BP_One`. Without `own` he bends his knees and his back as far as his eyes go down, and his legs hang in the air. When `moves.json` or one of its clips does not open, the log says so and he walks with a plain gait that fits any body (`Moves::plain`). A pack lists that under what it lost.

**A game with a loop of its own** does the same with `heaven_anim::own::Own`, or with a `Stage`:

```rust
// Before the game takes its first step in this scene.
game.traces.drawn_feet = stage.embodies(Some(&root.join("BuildData")));
// For free steps only. Turn this off for staged hands and rides.
walker.leans_over = game.traces.drawn_feet;
// In Carry, use walker.carry_eye(&camera, staged.is_some()) for eyes.
// For a ride, use game.mounts() so his head follows the view as he straightens.
// In every picture, after `passed` and `mounts` and before `frame`. None while something else has him.
let goes = walker.goes(&camera);
let beat = stage.walks(Some(&goes), &|at| heaven_game::walker::ground(&solids, walker.feet, at));
walker.treads(beat);
// While the stage holds the tracks for this place, before drawing it.
stage.footprints(&solids);
```

The legs follow the height of the colliders. Each shoe leaves a print between its heel and the ball of the foot as it lands. The drawn snow can sink below the collider. Give `walks` another height where a game knows better.

## 11. A whole game: scenes, text and a window

`heaven-play` puts everything together. A game fills in a `Host` and hands over the words of its command line:

```rust
use heaven_play::Host;

let host = Host {
	root: checkout,                           // with BuildData and Saved in it
	home: exports,                            // the folder with `raw` and `baked`
	rules: vec![own.join("translate.json")],  // materials of the game
	shaders: vec![own.join("shaders")],
	fonts: (fonts, "Text.ttf".into(), "Bold.ttf".into()),
	engine: None,                             // the shaders of the engine, in a packed game
	rides: Some(vehicles::open),              // None without anything to drive
	weathers: Some(weather::open),            // None without weather
};
heaven_play::run(&host, words)?;              // play, try, rehearse, sync, shot, film, films or place
// Or launch the native Rune director workspace in-process via `heaven_regie::run(&host, config)`.
```

* A scene is a text and a staging under `BuildData/Story/<Scene>`, and a plan under `Saved/Scenes/<Scene>/plan.json`. The game brings the tool that makes the plan.
* `heaven_game::Ride` is a vehicle: it gets what a cue asks for and what the player holds down, and gives back meshes, lamps, sounds and events that a cue can wait for.
* `waits` in a cue says where the player has to be: `{"near": "Somebody", "within": 3}`, or `{"at": "spot"}` for a spot of the place. With `within` beside `at`, that many metres from the middle of the spot count instead of its own size. The guide and whoever stands in for a player go by the same number. `most` is after how many seconds it goes on anyway.
* The hands of the player (`heaven_game::Handles`) are left out of a cue whose `vehicle` has something for him to do: `drives`, `does`, `looks_at` or `goes_on`. In a cue where it only stands there or carries him, they begin as in any other.
* A saved game goes on at its moment. When the scene was over, or its text has no such moment any more, the scene begins again, and of the save only the story so far and what `Handles::save` gave count. So a line or cue may get another name after a release.
* When the next scene does not open, the one that is over stays on, and a page says why, with "Try again" and "Quit". When the game cannot save itself, the player reads why over the picture and on the pause screen, and once more before he quits. `heaven.log` has both. When not even the scene that was over opens again, the program ends with both reasons and saves nothing. A game that was kept after the end of a scene begins that scene again, with everything that the player learnt in it.
* `BuildData/Soft.json` says per place which of its meshes give way: `ground` out of `assets/grounds.json`, `on` with the names of the meshes, `sinks` and `deepest` in metres. Whoever stands, kneels or lies there goes to the drawn ground, sinks in and leaves a print. A runner is what is long and narrow, lies under a foot and glides: `runners` is how far it is pressed in, and `BuildData/Runners.json` says by shape which part of it lies on the snow: `from` and `until` along it, and `half` its width. What stands in the snow and does not glide, such as a pole, has `{"points": [{"at": [0, 0, 0], "half": 0.03}]}` there: where each tip is on the axes of the shape, and half of how wide the hole gets.
* What the player leaves in that ground, and the doors and things that he moves, last. See [What the player leaves behind](#what-the-player-leaves-behind).
* A prop that the staging hangs on somebody's head and marks with `"lips": true` hangs between her lips. It goes with the lower one when she speaks, drops when they part and lags behind a quick nod. Within 0.2 seconds of a hand that gives or takes it, it is where the plan has it. `heaven_anim::lips` has the numbers. A prop on any other bone is left alone, and a lamp that hangs on such a prop stays where the plan has it. What hangs before the eyes of a player who looks for himself stays where [`hands`](#11-a-whole-game-scenes-text-and-a-window) puts it.
* A cue or a line with `hands` shows the staged body of the player. A still, a film of the strip and the review window do so as well, also where no camera directs. `Stage::leaves_him` says when nobody stands there.
* Cloth in a raw file may bring along what pushes it: `pushes` in its header has a joint and a line in it for each part, and `push0_points` with `push0_indices` the skin around that. The cloth settles and turns with the joint of the first one, so begin with the one near which it is sewn on, such as the neck for a collar. A collar does that for a chin, because the body that it is baked on has no head. Such cloth also gives way where the fitted shape already lies in the skin. Without `pushes` the hips and the legs push it, as before.
* `BuildData/Cushions.json` says by mesh which cushions give way under whoever sits, leans or kneels on them: `up` is the way out of the filling on the axes of the mesh, `deepest` the most that it gives way, and `padded` how many metres of clothes lie between a body and the cover. Half of a hollow is gone in `springs` seconds. The last `keeps` metres of it take `fills` seconds for every half. The mesh needs triangles of at most 2.5 cm, or it gets patches over it. Such a cushion may move, turn and be somebody's prop.
* `heaven_play::Weathers` adds to a picture that is ready but for its captions: haze, things in the air, a glass before the eyes. It hears whether the eyes are under the open sky.
* `play --film`, `film` and `films` capture H.264 MP4s with AAC sound directly through a 4-slot GPU NV12 `Readbacks` ring and a background FFmpeg writer thread (NVENC when available, with libx264 fallback). Every game delegating to `heaven_play::run` inherits these defaults automatically:
  * **Default review capture (`film`, `play --film`, `films`):** `1280x720`, `30 fps`, `Quality::Balanced`, `--sharpest 1024` (caps texture mips to cut VRAM per process so 4 to 6 concurrent renders fit on a 10 GB card), `--warmup 12`, and NVENC `-preset p2`. Keep `--fps` at 24 or 30; review capture runs several times faster than realtime without lowering frame rate.
  * **Archival capture (`--final`):** `1920x1080`, `30 fps`, `Quality::Whole`, `--sharpest 4096`, `--warmup 40`, and NVENC `-preset p4 -tune hq`. Any flag (`--size`, `--quality`, `--sharpest`, `--warmup`, `--fps`) overrides the preset.
  * **Parallel segments (`film <Scene> <from> <until> --jobs N`):** splits a long stretch into `N` frame-exact parallel workers while mixing audio on the CPU, then concatenates losslessly with `ffmpeg -c:v copy`. Each segment starts with `--warmup` frames of temporal history, so minor hair, cloth or weather seams can appear at segment joins.
  * **Warm multi-clip batches (`films`):** opens one `Session` (one Vulkan device, compiled shaders, DLSS context and loaded assets) and renders multiple directed or stand-in route clips back to back with zero cold-start overhead between clips of the same scene:

```bash
<game> films Hall:10:25:Saved/a.mp4 Hall:40:55:Saved/b.mp4 route:Hall:30:Saved/walk.mp4
<game> films --spec jobs.json
```

`--spec` (or `--spec -` for stdin) reads a JSON array of objects `{ "kind": "film" | "route", "scene": "...", "from": 0, "until": 30, "out": "Saved/out.mp4", "fps": 30, "route": "1,2" }`.

### What the player leaves behind

Set `"fixed": true` on a ground in `BuildData/Soft.json` if its meshes are exported as movable for deformation but stay in the same place. This lets feet and runners leave marks on them. Leave it out for moving platforms, since marks stay at their world positions.

While somebody plays, his feet and the runners and poles of what he drives press into the ground of `BuildData/Soft.json`. So do the runners and poles that the staging moves, and the feet of everybody whom a vehicle carries. `heaven_game::Traces` (`Game::traces`) keeps that for each place, with the doors and things that he moved. It goes along into linked scenes and maps, back again, and into a saved game. `Game::forgets` empties it for a new game. A game that calls `heaven_play::run` or uses `Table` gets all of this without a line of code.

* **Steps** come from the shoes when the stage draws the walking body. Otherwise `Game::until` takes them from `Roam::feet`, which has a `Footfall { at, yaw }` for each step. For anybody else who walks live, call `game.traces.steps(&roam.ground.solids, &feet)`. People whom the staging moves leave prints already, and so does whoever a vehicle carries: `Stage` leaves a print where a foot of `Ride::mounts` or `Ride::others` stands on soft ground. A foot of `Ride::mounts` sinks in as well, and whoever says where `Ride::others` are puts their feet in the ground himself. A foot on a runner leaves none. A hard shell that hangs under a foot, such as that of a rigid boot, counts as its sole.
* **Runners** come from `Ride::glides`, which gives meshes with their places. By default it gives everything in `Ride::drawn`. Only shapes in `BuildData/Runners.json` leave a track, only while they lie on soft ground, and only where `runners` in `Soft.json` is more than 0. Always give them in the same order, because the first runner of a mesh goes on with the track of the first one before. A track begins when its runner is down and ends when it lifts, and it does not cross a jump that nothing could slide. When a ride puts itself somewhere near by, `Ride::was_put` says so once, and no track leads there. A small part that `Ride::drawn` has right over a runner, such as a binding, is laid on the drawn ground along with it.
* **Poles** come from `Ride::glides` as well. A tip goes in as deep as it is under the ground, with a mark for about every 8 mm, up to `deepest`, and only where it is slower than about a metre a second. In passing it leaves nothing.
* **Runners and poles of the staging** need nothing. Each prop with a shape out of `BuildData/Runners.json` has its own track, by its name, also in a part that the staging directs. A film of the staging alone has none.
* **Weather** does nothing until a game says so. `Weathers::settles` is asked for every picture:

```rust
use heaven_play::scene::{Climate, tracks::Settles};

fn settles(&self, climate: Option<&Climate>) -> Option<Settles> {
    let storm = climate.is_some_and(|it| it.weather == "storm");
    Some(if storm { Settles { snow: 0.03, drift: 0.02, melt: 0.0 } } else { Settles::default() })
}
```

* All three are metres for each hour that somebody plays. `snow` fills marks and lets new ones go deeper, up to `deepest`. `drift` only fills. `melt` makes marks shallower and takes fresh snow first. Snow and drift stay out from under a roof. The weather holds for all places at once. A saved game has what fell so far and not the weather itself. Without `Weathers`, set `game.traces.weather`, again after every new or loaded game.
* **Things** move with `Tells::Moves { name, to }` out of `Handles::tick`, or with `Roam::moves(name, to)`. The name is that of the actor, and the thing has to be under `movable` in the `export.json` of its folder. Doors need nothing. While a scene moves the same thing, the scene has it. `Game::moved(place)` lists everything that stands elsewhere, for whoever draws that place.
* **A place keeps the newest 6000 marks**, and all places together 16,000. A foot is one mark, and a runner leaves one for about every 0.7 of its length, and more in a turn or when it skids. One on its edge cuts in deeper on that side. So two runners of 1.3 m have the last 2.7 km or so of a straight way. The places where he was the longest ago lose theirs first. 64 places and 256 things in each are kept.
* **A saved game** has all of it under `saved.world`, and leaves that out when nothing is there. A game from before this opens without any of it, and one in which it is damaged opens without it as well.

```json
"world": {
  "sky": { "fresh": 0.03, "filled": 0.05, "melted": 0.0, "second": 812.4 },
  "places": {
    "Hill": {
      "visit": 3,
      "marks": "0 1 90 -7980 0 0 0 0 500 0 12;0 1 -300 -6090 0 0 40 650 300 0 15",
      "moved": [{ "name": "Gate", "from": [4, 0, 0], "to": [0, 1, 0, -1, 0, 0, 0, 0, 1, 4, 0, 0], "door": { "open": 1, "wants": true, "other": false, "pushed": false } }]
    }
  }
}
```

A mark is eleven whole numbers: the kind of ground by its place in `Soft.json`, 1 under the open sky, X, Y and Z in millimetres, how far it is turned in thousandths of a radian, half its width and length in millimetres (both 0 for a foot, and only the second 0 for the round hole of a pole), its depth and what had filled there by then in tenths of a millimetre, and the second at which it was made. A runner that leans over has one more: how far it leans to its own right against the ground, in millimetres for each metre. So adding a kind of ground to a place goes at the end of its list, or marks in saved games change to another one.

### Somebody who leads the player

A staging can say that one of its cast leads the player through some of its cues and heeds where he is. Without `companion` in `montage.json` nothing changes: the strip plays as it was made.

```json
{
  "starts": {"after": "Arrival"},
  "cues": {
    "guide_crosses_hall": {"take": 12},
    "guide_climbs_stair": {"take": 9, "loop": 3, "waits": {"near": "Guide", "within": 3}}
  },
  "companion": {
    "who": "Guide",
    "cues": ["guide_crosses_hall", "guide_climbs_stair"],
    "near": 3,
    "far": 6,
    "slow": 0.75,
    "fast": 1.1,
    "patience": 20,
    "yields": 2
  }
}
```

| Field | Meaning |
| --- | --- |
| **`who`** | Her name in the cast of the text. In the plan she needs a body of her own |
| **`cues`** | The cues in which she leads. They already have her walk in the plan. In lines, choices and all other cues she does what she was staged to do |
| `near` | Metres that he may be behind her, along her way, while she goes at her own speed. 3 without it |
| `far` | From so many metres behind on she waits. It has to be more than `near`. 6 without it |
| `slow`, `fast` | Shares of her own speed: how slow she gets when he falls behind, from 0.5 to 1, and how fast when he is as far ahead, from 1 to 1.3. 0.75 and 1.1 without them |
| `patience` | Seconds that she waits before she goes on without him, until he is near again. 20 without it |
| `yields` | Seconds that she stands before him when he is in her way and there is no room beside him. Then she goes on and he is pushed aside. 2 without it |

An unknown field, a cue that the text does not have, or somebody who is not in the cast is an error when the scene opens.

* **She stays on her strip.** Only its speed changes, so her way, the steps of a stair, her hands and what follows stay as they were staged. The strip only stands still where both her feet are down, nobody else walks and nothing flies. When no such moment comes within a second and a half, she goes slowly instead. `heaven_scene::plan::Tread` says where that is.
* **Voices keep their time.** While anybody can be heard to speak, and shortly before that, the strip goes at its own speed. Other sounds of the strip come when their moment comes, each once. A scene that is mixed as one recording of more than 45 seconds therefore never slows down.
* **She looks back** when he falls behind, while she waits, when he comes back, and when he looks at her from close by for half a second. On a stair she only does so while she stands. Her shoulders turn along only when her hands are free.
* **She goes round him** by at most 0.55 m where the floor is level and has room, and neither hand has anything to do in the next 2.2 seconds. A foot only leaves its way while it is in the air.
* **It ends with the picture of the staging.** While a camera has him, or the strip waits for something that he has to begin, she does not heed him.
* **What a cue `waits` for still counts.** `most` only counts seconds in which her strip goes on. Whoever stands in for a player goes along with her when nothing else asks for him.
* **A saved game has nothing of it.** It goes on at the beginning of its cue, as always, and she begins again with it.

The whole strip slows down with her, so everybody else in such a cue slows down as well. Give a cue to her alone, or let the others stand in it. `Event::at` of a cue or line that follows without a stop is when it would have come at her own speed.
