# A cut to a shot that is already settled

DLSS builds a picture out of the ones before it. After a plain cut there are none, so the first pictures of a shot miss detail, and the light that bounces in the room has to be learned again. When the program knows the next shot, it can say so:

```rust
frame.next = Some(Next { camera: next_camera, fades: vec![] }); // every picture, from about a second before the cut

frame.next = None;                                              // the cut itself
frame.camera = next_camera;
frame.cut = true;
```

The renderer then builds up the history of that camera behind the picture. The first picture with that camera and `cut` starts with it. After a preparation of 50 pictures the shot begins as if it had stood for 25.

* **Say it in every picture.** The camera may move, but a leap starts it anew. After eight pictures without `next`, the history is too old and the cut is a plain one.
* **`fades`** are the `Frame::fades` of the coming shot, for example for a ceiling that only one of the two cameras looks through.
* **[Repaint](repaint.md) at any time.** The history behind the picture forgets the old colour as the one on the screen does, also of what changed between two of its pictures or at the cut itself.
* **What changes at the cut itself still settles**, such as a lamp that only burns in the new shot. Things, materials, lamps and exposure count for both shots. Change them before the cut or let them glide.
* **Say one shot while the program starts.** The first one makes a second DLSS history, which took 55 ms on an RTX 3080. After that it stays. `Renderer::forget_next` gives the memory back.
* **Only for `Settle::Network`.** With Own, with `Patience`, or while `Frame::outside` or `Frame::soft` is used, `next` does nothing and a cut is a plain cut.

## What is shared

| For both cameras | For each camera |
| --- | --- |
| Shapes, textures, blocks, and what rays meet | The history in DLSS |
| Lamps and the light in the cells | Colour, normal, albedos, distance, motion and depth at the input size, 46 bytes a pixel |
| Everything that is only needed while a view is drawn | The place in the pixel that each picture looks at |

One picture draws the coming view, and the next one hands it to DLSS. So no picture pays for both, and a preparation of a second gives 25 pictures at 50 Hz. Something that moves is in every second picture of that view, so its step since the last one counts double there.
