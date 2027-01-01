# Hands, props and ground: look and measure

How to see any scene of handled things close by, what the numbers beside it mean, and how the gate notices that the engine got worse. The code is in `crates/heaven-bench` (pictures and gate) and `crates/heaven-anim/src/{clear,handling}.rs` (numbers).

## Look

```bash
cargo run -p heaven-bench -- show --case pinch_from_box --out /tmp/pinch --film
cargo run -p heaven-bench -- show --case pinch_from_box --heat --out /tmp/pinch
```

| Flag | What it does |
| --- | --- |
| `--case <name>`, `--played <file>` | A scene of `crates/heaven-bench/scenes/`, or one that was saved with `--save <file>` |
| `--from s`, `--until s` | Only this stretch |
| `--every n` | Also a picture of every n-th frame in every view |
| `--film` | `film.mp4`: the close view large, the side and everybody beside it. Needs `ffmpeg` |
| `--heat` | A ring on every pad: green touches, red is off, blue is in, with millimetres |
| `--grasp n` | A view that stays at one hold. May be given more than once |

The close camera looks at the hold that began last, from a little before the hand gets there until it has gone. It stays on one side as long as nobody stands in the way there, and cuts when the next hold is far away.

It writes `sheet.png` (moments through the scene and those at which something is worst), each of those pictures by itself, and `numbers.json`. Red words on a picture are beyond their limit at that very moment. It needs a graphics card. When others use the card as well, put `flock /tmp/heaven-gpu.lock` before the command.

People are drawn out of the same bones and radii that the numbers use, so the skin of a pad lies within 0.4 mm of where it is measured. A scene that names a ground gets it with its prints, crumbs and dust, in squares of 2 mm close by.

## Gate

```bash
cargo run -p heaven-bench -- gate            # pass --all for every ok row
tools/verify --handling                      # runs the same gate
cargo run -p heaven-bench -- gate --write
```

With `--case <name>` it prints every row for that scene and says first what is wrong, with who, when and how much. Without `--case`, `gate` prints only failing, improved, or known rows plus a summary line (pass `--all` for the full table).

It works out every scene, measures it and holds it against [benchmarks/handling.json](../benchmarks/handling.json). It needs no card. It fails when

* a number is beyond its limit,
* a number got more than 10 % worse, and more than a small step that nobody sees (0.1 mm, 0.5 degrees, 0.02 s),
* a case that is listed with `fails` works now, so that the list only gets shorter,
* a case or a number is new, or is gone, or is no number at all.

A case with `fails` is known not to work. Only the numbers that were beyond their limits when it was written may be so, and no further: every other number counts as in any other case, and it may not fall apart altogether.

`--write` only writes a number that is better or new, and takes a case that works off the list. To let a value be worse, or to list a case that does not work, edit the file by hand and say why in the pull request. A limit in the file can only be stricter than that of the engine in `HandlingLimits`.

## Numbers

`heaven_anim::handling::METRICS` has all of them in order, and `HandlingLimits` has the limits. How far joints go stands in `heaven_anim::anatomy::Limits`, for whoever solves a pose and whoever measures one.

| Number | What it says | Limit |
| --- | --- | --- |
| `pad_off`, `pad_in` | How far a holding pad is off or in what it holds. Something round may lie anywhere within 60 degrees of the middle of a pad; a nail holds nothing, and counts as off by up to a finger | 2 mm |
| `pad_slip` | How far it wanders over that while it holds | 1 mm |
| `opposed`, `apart` | Two pads that do not press against each other: by their angle, and by how far their lines of force are beside each other | 20 degrees, 4 mm |
| `palm_off` | Room between a palm and what it holds | 3 mm |
| `open_grip` | How far the two most opposite contacts of a palm grip are from pressing against each other. A hand that only pushes one way holds nothing | 60 degrees |
| `through` | Hands in things or in each other, any two things in each other, and things in firm ground. What is in a slot has the numbers of that slot instead | 1 mm |
| `body` | Hands, forearms and things in a trunk, neck, head, arm, leg or foot, her own or somebody else's, also what she stands on. Lips may have 12 mm of a thing | 3 mm |
| `fingers` | Fingers of one hand in each other or in their own palm | 0.5 mm |
| `slot_off_mm`, `slot_off_deg` | A thing that is not on the line of its slot | 0.5 mm, 1 degree |
| `jump_mm`, `jump_deg` | A thing that jumps when it changes hands | 0.5 mm, 0.5 degrees |
| `elbow` | Height above both shoulder and hand in a forward reach. Up and forward follow the chest | 0.10 m |
| `wrist`, `ankle`, `joints` | Degrees beyond what a joint does. `joints` has fingers, elbows and knees | 0, 0, 0.5 degrees |
| `snap` | How suddenly a hand is on somebody or off her again: the jolt of its wrist or a pad within 0.15 s of the begin and end of a hold, for a thirtieth of a second | 10 mm |
| `held_by_nothing` | Seconds that a thing hangs in the air, slides over nothing, is in a hand that does not hold it, or is said to be on a thing, between lips or on a body that it does not touch | 0 s |
| `lost` | Seconds that somebody or something is nowhere, since its place is no number, and the length of a grasp or a slot that nothing was measured of | 0 s |
| `missed` | How often the solver itself said that a hand or a foot does not get there | 0 |
| `over_print`, `in_print` | In ground that gives way: how far a sole that stands, or the lowest place of a thing that lies, hangs over the floor of its own print, and how far any of it is under that | 10 mm |
| `flight_jolt`, `wrist_step`, `reach_peaks`, `reach_jerk` | How smooth it is. A natural reach has one peak of speed | none yet |

## A hand that has somebody

```json
{"does": "holds", "who": "large", "hand": "left", "whose": "small", "part": {"palm": "right"},
 "grip": {"palm": ["thumb", "index", "middle", "ring", "little"]}, "from": 2.0, "until": 4.6, "comes": 1.4, "goes": 1.2, "gives": 0.15}
```

| Field | What it says |
| --- | --- |
| `part` | `{"palm": side}`: palm to palm, and with fingers in `grip` her own fingers close as well. `{"back": side}`: on the back of her hand |
| `grip` | Always a `palm`, with the fingers whose pads have to touch her. Leave the thumb out for a hand that only lies on hers |
| `from`, `until` | When it has her, and when it opens. Without `until` it keeps her |
| `comes`, `goes` | Seconds of the way there and back, 1 each when left out. Below about 1 s the fingers open so fast that `snap` may say so |
| `gives` | Metres that she brings or lets her hand be drawn to the other, at most 0.5. Without it her arm stays as it was, and only her fingers close |
| `across` | Degrees that the fingers are turned from hers. Without it the hand goes as its wrist likes best |
| `elbow` | Which way the elbow of the holding arm goes |

How the hand lies is found once on her skin and does not change after that, so it follows her when she breathes, walks or turns, and nothing slides. The one who holds leans as far as the arm needs. What does not get there is said with the second, who and why.

* `worn` of a person says how thick what she has on her `hands` (left, right) and her `sleeves` are, in metres. Hands stay outside them.
* `lies` lays somebody on her back, with her arms beside her. Her score is written as if she stood. `at` is as high as what she lies on.
* `Bodies::take` hands `play` a motion that is ready. Then only the arms and hands of that body change.
* In the bench, somebody whose name begins with `small` is 1.52 m tall and with `large` 1.88 m, with hands to match.

`hold_hands`, `hold_hands_walking`, `hold_hand_in_bed` and `hand_on_hand` show each of them.

## Writing a scene that can be done

Every field of a scene file is in [scenes.md](scenes.md).

**A rod that somebody takes out of a box with thumb and index finger needs its pads at least 13 mm over the rim, and at least 8 mm from its end.** So one of 8 mm thick that is to be taken 12 mm below its end stands out 25 mm or more. In `pinch_from_box` every try with the pads 13 mm or more over the rim passes all limits, and every try with 12 mm or less fails:

| Rod stands out | Heights that work, of 8, 10, 12, 14, 16, 18 and 20 mm below its end |
| --- | --- |
| 22 mm | 1 |
| 26 mm | 3 |
| 30 mm | 5 |
| 32 mm | 6 |
| 34 mm | 7 |

What stops it is the thumb of the one who holds the box: it stands 25 mm over the rim, right beside the rod. Fingertips reach 9 mm below their pads and meet it, and from the other side the wrist does not come round. The spare fingers are far away from all of this. When a box is fuller than that, let the rod be pushed up first, or let the box be held lower.

**A fingertip pushes.** It carries nothing, so a thing that somebody has needs a pinch, a palm with fingers, or two that push from both sides or both from below. The same goes for a flat hand, a palm without fingers. Either opens a lid or shuts it by pushing on the side that comes towards it, and `play` says that it cannot pull when the part goes away from under it, also when it is on a knob of that part. A hand at a handle does both.

## What no number sees

* `body` uses pills out of the bones. Against five scanned bodies half of the skin lies 2 to 24 mm outside them, and a bust up to 9 cm. So a hand may be a little in a soft place without a fault. The head was never held against a scan. Sizes of hands, the depth of a palm and the place of a mouth are the mean of twenty scans.
* A thing that balances on an edge, starts to slide by itself, or slides on for ever counts as lying on something.
* Legs that go through each other, hair and clothes are not looked at.

## What is known not to work

* A ball of 40 mm with a palm and all five fingers is a miss. With a thumb and two fingers it holds, which is how people take it.
* At 24 and 25 pictures a second the thumb of a very small or very large hand (85 % and 118 %) slips 1 to 2 mm on the small lid of `flip_lid`. At 30 and more, and for hands in between, it holds.
* A slim box that stands upright, taken with the whole hand, needs an anchor whose `out` points to the side of that hand. From the front the wrist does not get there, and `play` says so.
* Two flat hands close together on one thing, or the arms of two people in the same place under it, end up in each other. `play` says so. Put the anchors further apart. Only a hand on its way to a hand of somebody goes around the arms of others.
* Nothing can be put down on something that moves meanwhile, such as a tray that somebody carries.
* A square or flat stick that goes from a mouth to a hand and back asks too much of the wrist, and `play` says so. A round one does not.
* When somebody takes a round thing over by an anchor on the far side of it, and it then goes somewhere without `along` or `out`, her wrist may have to go too far. `play` says so. Give the anchor of the second hand an `out` that points the other way, or give `goes` a direction.
* A hand that has a thing in a pinch can push a second thing with a spare finger only when that is within reach of the pinch as it stands. If not, `play` says how far it is off.
* A second fingertip that joins a pull halfway through is not checked for pulling something away from under itself. `play` only looks at the grips that are there from the start of the pull.
* Of somebody else a hand can only have a hand, by its palm or its back. There is no grip yet for a forearm, an upper arm, a shoulder, a cheek, the back of a head or hair, and no face that comes close to another one. Nobody can be helped up or pulled along.
* Whoever leans to somebody much shorter while both walk leans aside further than looks at ease. Put them closer together, or let the other one give more.
* A body whose motion was ready does not lean, so its hand only gets as far as its arm.
* The end of a walk that stops at full pace can shift the hips by 12 to 15 cm between two pictures, also when nobody holds anybody. End it with shorter steps, as `hold_hands_walking` does.
* Two people who each hold something that hangs on what the other one holds have no solver of their own.
* Walking in a scene was only tried on flat ground.
* Skin that is pressed gives way, and does not turn pale.
* Whether a grip looks like one that somebody would choose. Look at the sheet.
