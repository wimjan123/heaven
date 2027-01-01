# Changing a material between frames

Call `renderer.repaint(id, material)` before drawing the next traced frame. Keep the same material ID and leave `frame.cut` alone. Repainting an ID several times before a trace counts as one change, even across `Base::Keep`. Restoring its original value cancels the change. A repaint that changes nothing visible, such as a parameter the look ignores, leaves the picture exactly as it was.

With `Settle::Network(Quality::Quality)`, the driver chooses the Ray Reconstruction preset by default. For frequent colour changes, call `renderer.set_dlss_preset(DlssPreset::E)?` before the first network trace. Preset E is the one tuned and checked most. The renderer returns an error if the network is already open. Check `renderer.has_network()` after the first trace if the application needs to distinguish DLSS from the automatic Own fallback.

With `Settle::Own(Quality::Quality)`, repaint detection is automatic. Set `frame.stationary = true` only while the camera, geometry and lighting are fixed apart from repaints. This lets fine detail accumulate over more samples. Turn the hint off during animation, moving shadows, texture updates or changes of lighting: with the hint on, a moving lamp or object leaves a ghost that takes seconds to fade.

## What loses history

The renderer keeps the previous value of each changed material until a trace succeeds. For DLSS it also keeps the value before the latest change for seven more traces, because the network can bring old colour back from its own history after the change itself.

The visibility pass compares old and new paint at every visible layer of a changed material: colour, emission, normal, roughness and model. The diffuse guide's alpha carries the largest colour step, so a small step of a fade is told apart from a jump. Any change in `rough` or packed non-colour fields (`pack().xzw`, quantized) forces a full step (`amount = 1`). Secondary rays (`bounce.slang`, with `spot.near = false`) compare `color` and `glow * exposure` and mark the pixel as having changed light. Snow on people (`Frame::powder`) lies on both paints alike, and ground that gives way follows the material of the ground below it.

* Own keeps its illumination history for a change of paint alone. In the upscaler, wherever changed samples cover the filter, the kept picture is limited to the colour range of the current samples and counts for at most a quarter of a new sample. A changed bounce restarts the illumination of that pixel.
* DLSS gets an off-screen previous position for input pixels whose light changed, and for those whose own paint changed while their eight neighbours changed too, so edges and objects in front keep their real motion. A step under 0.1 does this on alternating halves of those pixels per frame, so a fade does not reset at full strength every frame. After the network, output pixels that see changed samples are limited to the colour range of the current samples along edges of one hue, and may brighten by at most 10% towards the current samples inside a changed surface.

The marks describe surfaces and light paths sampled during the trace. They do not track arbitrary texture edits, unobserved light paths or changes in visibility caused by removing geometry. Use a cut for an unrelated shot.

## What did not work

* An off-screen previous position over a border of two input pixels around every changed sample. Old colour was gone, but untouched objects in front of a changing one got dark scratches and stepped edges, because the network rebuilt them from a single jittered sample.
* Marking every pixel of a repainted material. A number repainted every frame on wood that does not use it gave the chair in front stepped edges and took the motion of a whole wall.
* A positive responsivity guide alone (preset F). It left almost the entire old colour on some pixels, and only preset F reads it.
* Rescaling the history by new over old paint. The network's history is internal, and doing it on the output needs the ratio at output resolution. Along an edge between very different colours, a ratio blended from input samples is badly conditioned and gives a bright halo.

## Reproduce the regression tests

```sh
cargo test -p heaven-render --test light repaint_ -- --nocapture --test-threads=1
```

`repaint_drops_only_the_old_colour` draws 150 tiles separated by subpixel seams against a fixed background, changes red-tinted grey to neutral grey, and checks that no pixel keeps more than 6% of the old colour in frames 2 to 32, with Own and presets Default, D, E and F, while a separate still strip changes at most 1.4 times as much as without a repaint. `repaint_also_reaches_a_reflection_after_keep` shows a repainted light source only in a mirror, with a kept frame between the repaint and the next trace. `repaint_unused_parameter_preserves_picture` repaints a parameter the look ignores every frame and expects the same pixels as no repaint. `repaint_behind_keeps_foreground_detail` fades a wall behind sloping bars, still and moving, and expects the bars within 15/255 of a run without a repaint. `repaint_follows_a_one_second_fade` expects a 50-frame fade to lag by at most 5% of its step.
