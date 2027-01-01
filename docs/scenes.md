# Scene files

Everything that a scene of [`heaven_clip::scene`](../crates/heaven-clip/src/scene.rs) can say: who is there, what things there are, and who does what with them. How to play one from a game stands in [using-as-engine.md](using-as-engine.md#people-who-handle-things), and how to look at one in [handling.md](handling.md).

Lengths are metres, times are seconds from the beginning of the scene and weights are kilograms. In the world +X is left, -Y is forward and +Z is up. `at` and `off` are `[x, y, z]`, and `turn` is a quaternion `[x, y, z, w]` of length 1. In `palm` both are something else, as said there. Angles are degrees in `faces`, `boots`, `palm` and `lands`, and radians in joints, `works`, `pieces`, `free` and `lifts`.

Fields in **bold** have to be there. The others may be left out. An unknown field is an error.

## A whole scene

Somebody takes a jar by its neck, lifts it for a look and sets it back.

```json
{
  "about": "Take a jar from the table, look at it and set it back.",
  "people": {
    "one": {
      "score": {
        "about": "Stand at the table",
        "duration": 3.6,
        "beats": [{"time": 0, "intent": "Look at the jar", "gaze": [-0.20, -0.36, 1.14]}]
      }
    }
  },
  "props": {
    "table": {
      "starts": {"lies": {"at": [0, -0.56, 0.46]}},
      "is": {"weight": 40, "solids": [{"hull": {"box": [0.48, 0.29, 0.46]}}]}
    },
    "jar": {
      "starts": {"lies": {"at": [-0.20, -0.36, 1.0]}},
      "is": {
        "weight": 0.48,
        "solids": [
          {"hull": {"round": [0.035, 0.08]}},
          {"hull": {"round": [0.015, 0.055]}, "at": [0, 0, 0.135]}
        ],
        "anchors": {
          "neck": {"at": [0, 0, 0.135], "along": [0, 0, 1], "out": [-1, 0, 0], "wide": 0.03, "long": 0.09, "round": true}
        }
      }
    }
  },
  "acts": [
    {
      "does": "takes", "who": "one", "hand": "right", "prop": "jar", "anchor": "neck",
      "grip": {"palm": ["thumb", "index", "middle", "ring", "little"]},
      "from": 1.0, "until": 2.6, "comes": 0.85, "goes": 0.85
    },
    {"does": "goes", "prop": "jar", "anchor": "neck", "to": {"world": {"at": [-0.16, -0.32, 1.29]}}, "from": 1.1, "until": 1.65},
    {"does": "goes", "prop": "jar", "anchor": "neck", "to": {"world": {"at": [-0.20, -0.36, 1.135]}}, "from": 1.95, "until": 2.5}
  ]
}
```

A test plays this one. The others are in [crates/heaven-bench/scenes](../crates/heaven-bench/scenes):

| File | Shows |
| --- | --- |
| `lift_bottle` | One person lifts a bottle from a table and sets it back |
| `pinch_from_box` | Two people: one holds a box, the other takes a rod out of a slot and brings it to her lips |
| `lips_and_back` | From lips to a hand and back |
| `flip_lid` | One hand holds a case, opens its lid and turns a wheel on it |
| `open_door` | A handle on a door that turns, and somebody who walks along |
| `drop_soft`, `drop_long` | A limp thing that falls, and a long one that ends exactly somewhere |
| `step_in` | A boot that goes in toe first |
| `prints` | Ground that gives way |
| `hold_hands`, `hold_hands_walking`, `hold_hand_in_bed`, `hand_on_hand` | Person-to-person hand holds (standing, walking, lying down, and hand on hand) |

## The scene

| Field | Meaning |
| --- | --- |
| **`about`** | What happens, for whoever reads it |
| **`people`** | By name. `Bodies::human` gets that name and gives the skeleton |
| `props` | Things by name |
| `acts` | What people do with things, in any order |
| `ground` | A name of [assets/grounds.json](../assets/grounds.json), such as `powder_snow`, when it gives way. Without it the ground is firm |

### Somebody

| Field | Meaning |
| --- | --- |
| `at` | Where the middle between her feet is. The middle of the world without it |
| `faces` | Degrees that she is turned to her left, from -Y. 0 without it |
| **`score`** | What her body does. Everybody in a scene has the same `duration` and `fps`, which is 60 without it |
| `boots` | `[ahead, behind, aside]`: degrees that boots let her ankles go. Without it her feet are bare |

A score is written as if she stood in the middle of the world and looked along -Y. `at` and `faces` then put her in her place. It needs an `about`, a `duration` and `beats`. Each beat has either a `time` or a `span`, an `intent`, and as needed a `gaze`, `contacts` of feet, `targets` and `energy` from 0 to 1. Without any contacts she stands where she is. The hands of an act come on top of it, so a score needs no target for a hand that takes something. All fields are in [score.rs](../crates/heaven-clip/src/score.rs).

### A thing

**`is`** says what it is, and **`starts`** where it is before anybody does anything:

| `starts` | Meaning |
| --- | --- |
| `{"lies": {"at": [..], "turn": [..]}}` | In the world. `turn` may be left out |
| `{"in": {"prop": "box", "slot": "left", "tail": "end", "deep": 0.03}}` | In a slot of another thing, with its anchor `tail` this far under the mouth. The `along` of that anchor has to look into the thing, so out of the slot |
| `"held"` | In a hand or between lips from second 0. A `takes` or `lips` from 0 says how |

`is` is a [`Prop`](../crates/heaven-asset/src/prop.rs), on its own axes:

| Field | Meaning |
| --- | --- |
| **`weight`** | Kilograms |
| **`solids`** | Its shape, out of one or more hulls. Each has a **`hull`**, its `at` and `turn`, and `part` with the joint that moves it |
| `about` | What it is, for whoever reads it |
| `middle` | Where its weight is. Its own zero without it |
| `feel` | `[grip, bounce, rolls]`: how well it grips, how much it bounces from 0 to 1, and how soon it stops rolling. `[0.5, 0.2, 1]` without it |
| `anchors`, `slots`, `joints` | By name: places for hands and feet, openings for other things, and parts that move |
| `pieces` | What something limp is made of. It then has no joints |

| Hull | Meaning |
| --- | --- |
| `{"box": [x, y, z]}` | Half of its size |
| `{"round": [radius, half]}` | A cylinder around Z, with half of its height |
| `{"pill": [radius, half]}` | The same with half a ball at each end. `half` is without those, so it is `2 * (half + radius)` high |
| `{"ball": radius}` | A ball |
| `{"tight": [[x, y, z], ..]}` | Tight around these points |

**An anchor** is a frame: its X is `along`, its Z is `out`, and its Y is `out` × `along`.

| Field | Meaning |
| --- | --- |
| **`at`** | The middle of what is held: of a rod its middle line, and of a flat side the surface |
| **`along`** | A unit vector the way that it is long. The thumb of a fist is on this side, and the toes of a foot that steps there point this way |
| **`out`** | A unit vector away from it, square to `along`. A palm or a fingertip presses against this |
| `wide` | Room between two fingers that hold it. 0 without it, for what is only touched |
| `long` | How much of `along` a hand can use, with `at` in the middle. 0 without it |
| `round` | `true`: a hand may come from any side, as with a rod |
| `part` | The joint that carries it, such as a lid |

**A slot** is an opening:

| Field | Meaning |
| --- | --- |
| **`at`**, **`out`** | The middle of its mouth, and the unit vector along which something comes out |
| **`deep`** | From the mouth to the bottom |
| **`size`** | `[a, b]`: how wide the mouth is along `along`, and square to that |
| `along` | A unit vector square to `out`. X without it, or Y for a slot that looks along X |
| `part` | The joint that carries it, such as a drawer |

**A joint** is a part that moves. The units after "or" are for one that slides.

| Field | Meaning |
| --- | --- |
| **`way`** | `"turns"` or `"slides"` |
| **`at`**, **`axis`** | A point on its axis, and the axis as a unit vector |
| **`heavy`** | Kilogram square metres about its axis, or kilograms. For a small lid that is a very small number, such as 0.000009 |
| `range` | `[from, to]` in radians, or metres. Without it the part goes round and round |
| `rest` | Where it is when nobody touched it. 0 without it |
| `rubs` | `[always, faster]`: newton metres that it always loses, and those for each radian a second. Or newtons, and those for each metre a second. `[0, 0]` without it |
| `snap` | `{"over": 0.6, "pulls": [0.03, 0.03]}`: from `over` on it goes by itself to the end of its range, and below that to the beginning, drawn by so many newton metres, or newtons. It needs a `range` |
| `bounces` | Which share of its speed it keeps at an end, from 0 to 1. 0 without it |
| `on` | The joint that carries it, such as the leaf of a door for its handle |

**A piece** is one stiff part of something limp. The first hangs on nothing, and each of the others on one before it. When nothing bends, every piece is where the prop is.

| Field | Meaning |
| --- | --- |
| **`name`** | What the next piece calls it |
| `on` | The piece that it hangs on. All but the first need it |
| **`at`** | Where it hangs |
| **`hull`**, **`middle`** | Its shape, and where the middle of that is |
| **`share`** | Its share of the weight. Together they make 1 |
| **`stiff`**, **`damp`** | Newton metres for each radian that it bends, and for each radian a second |
| **`bends`** | The most that it bends, in radians |

[drop_soft.json](../crates/heaven-bench/scenes/drop_soft.json) has a whole one.

## Acts

Each has **`does`** and **`from`**. `falls` has no `until`, `takes` and `lips` may leave it out, and the others need it. `hand` and `foot` are `"left"` or `"right"`.

| `does` | What happens | Fields |
| --- | --- | --- |
| `takes` | A hand has hold of a thing from `from`, when the fingers are closed, until they open at `until`. Without `until` she keeps it | **`who`**, **`hand`**, **`prop`**, **`anchor`**, **`grip`**, and those below |
| `goes` | A held thing leaves at `from`, is there at `until` and stays. Out of a slot it goes straight first | **`prop`**, the **`anchor`** that has to be there, **`to`**, and `along`, `out`, `over` |
| `lips` | Lips have it. A hand brings it there first, unless it is `held` from 0 | **`who`**, **`prop`**, **`anchor`** |
| `works` | A finger or hand that is on a moving part brings that to `to`: radians, or metres for one that slides | **`prop`**, **`joint`**, **`to`** |
| `falls` | Whoever has it lets it fall, with the speed that it has then | **`prop`**, and `lands` |
| `steps` | A foot goes onto a part of a thing: the `pivot` first, which is `toe`, `ball` or `heel`, and then the rest of the sole | **`who`**, **`foot`**, **`prop`**, **`anchor`**, **`pivot`**, and **`lifts`**, the radians that the sole is up when it arrives |

### How a hand takes something

| Field of `takes` | Meaning |
| --- | --- |
| **`grip`** | `{"pinch": ["thumb", "index"]}` between two pads, `{"palm": ["ring", "little"]}` in the palm with these fingers closed, or `{"tip": "thumb"}` for one fingertip that pushes. The same hand may take a second anchor with fingers that are free |
| `comes`, `goes` | Seconds that the hand is on its way there and back, 0.6 without them |
| `palm` | Only for a `palm` grip: how a small thing lies in her hand, so that a free finger reaches what it has to work. **`at`** is `[across, along]`, the metres that her palm is beside the middle of the thing, on the face that it lies on. **`turn`** is `[pitch, roll, turn]` in degrees on the axes of that face. The same numbers mirror for the other hand. Without `palm` the hand chooses |
| `free` | How far the hand may choose for itself: `turns`, `[from, to]` in radians around the anchor, and `slides`, `[from, to]` in metres along it. Nothing without it |
| `flips` | The thumb of a fist is on the other side |
| `elbow` | Which way the elbow goes, on the axes of her body. **Leave it out.** The arm finds its own way, and a wrong hint lifts the elbow over the shoulder. `play` refuses that, by the number `elbow` in [handling.md](handling.md#numbers) |

Fingers that hold nothing rest in a loose curl by themselves.

### Where a thing goes

| `to` | Meaning |
| --- | --- |
| `{"mouth": {"who": "one", "off": [..]}}` | Between her lips. `off` is on the axes of her mouth: X to her left, Z up and -Y out of it. It may be left out |
| `{"chest": {"who": "one", "off": [..]}}` | Before her chest, with **`off`** from the bone: X to her left, -Y ahead and Z up. This suits people of any size better than a place in the world |
| `{"anchor": {"prop": "table", "anchor": "edge", "off": [..]}}` | At an anchor of another thing. `off` is on the axes of that anchor, and may be left out |
| `{"world": {"at": [..]}}` | A place in the world |

`along` and `out` are unit vectors that say which way the anchor of the thing looks when it is there, on the axes of the goal: those of the mouth, the chest, the other anchor or the world. Without them it turns as the hand likes. `over` bends the way there: halfway it is this far beside the straight line, on the axes of the world.

`lands` is `"free"`, as it falls and without the field, or `{"at": {"at": [..], "turn": [..], "metres": 0.01, "degrees": 5}}` for a place where it has to end, with the most help that it may get. `turn` may be left out there.

## When it does not work

`Scene::check` finds a wrong name, a second outside the scene, and a thing that nobody has while it goes somewhere. `play` finds what a body cannot do, and says who, what, when and by how much. Then:

1. Look at it. `Budget::draft()` gives the motion with its faults in `Played::faults`. In a checkout of the engine, a file in `crates/heaven-bench/scenes/` can be drawn with `cargo run -p heaven-bench -- show --case <name> --out <folder>`, faults and all. Everybody is a mannequin there, so play it on your own bodies as well.
2. Change the things, not the limits. Give the hand more time with `comes`, bring the thing closer to her chest, or move an anchor. Things that nearly touch leave no room for fingers: see [Writing a scene that can be done](handling.md#writing-a-scene-that-can-be-done).
3. Look at the whole arm and not only at the fingers. The numbers do not say whether it is how somebody would do it.
