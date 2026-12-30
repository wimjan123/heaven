# Motion capture in Regie

Record a face with an iPhone and a body with any camera that a browser has, both at once and in time with the scene. Both are live on a character while you perform. A recording comes out as one folder with a description that you paste to an agent.

It needs no Unreal and no suit. Regie runs on the computer with the graphics card. The laptop and the phone only send what they see.

## What you need once

* [Tailscale](https://tailscale.com) on all devices, with HTTPS certificates switched on for the tailnet. A browser only gives its camera to a page that comes over HTTPS, and `tailscale serve` takes care of that.
* Live Link Face on an iPhone. Version 1.6 or later in either mode. *MetaHuman Animator* sends 251 controls of a MetaHuman, *Live Link (ARKit)* sends the 52 shapes of ARKit.
* `curl`, to fetch the models that find a body and hands while you perform. Only the first time.
* For the real motion afterwards: an NVIDIA card with 10 GB or more, and the models under [Solve the film](#solve-the-film).

## Record

1. Open the tab **Mocap** (V). Regie remembers the phone, or takes the only iPhone in the tailnet. Otherwise type its address.
2. Open Live Link Face on the phone and leave it in sight. Put it upright right in front of you at the height of your eyes. Stand upright, look straight ahead with a relaxed face and press **Kalibreer**. From then on your face, your eyes and the way you stand count from there, also in the recording. Do it again after the phone or the laptop moved.
3. For the body: **Kopieer adres voor je laptop**, open that address on the laptop and press **Camera aan**. The address stays the same, so keep a bookmark. Leave that browser tab in sight, because browsers slow down one that is hidden.
4. Pick the character and a frame in which one sees her well. **Studio** shows all of her before one plain colour that you pick, and dragging walks around her. **Scène** shows her where she is staged, and **Camera** shows you with the skeleton over it. **Gezicht**, **Lichaam** and **Lopen** say what of you she follows.
5. **R** counts down from three and records. With **Scène speelt mee** the scene plays with its sound from this frame, or through the range of the selected note, and ends the recording. R or Esc stops it earlier.
6. **Bekijk** plays the recorded face and body on the character. Write below it what has to happen, and press **Kopieer voor agent**.

For a better body, let a second camera look along from the side. Any film with sound will do, of a phone or a photo camera. Start it first, clap once when both run, and stand so that both see all of you, with light on your hands.

With **Ook op iPhone** the app also keeps a recording of its own, with video and depth. Regie copies it over afterwards and checks every file. Nothing is ever deleted from the phone.

## What a recording holds

`~/MotionCapture/Regie/<Scene>/<date-time>/`, or below `CAPTURE_HOME`. Only its owner can read it.

| File | What |
| --- | --- |
| `take.json` | Scene, frames, character, note, and for each track when it begins against zero |
| `face.csv` | The live face at 60 rows a second, in the table that Live Link Face writes itself. Row 0 is the first frame of the piece. `heaven-clip` reads it as the `from` of a `Recipe` |
| `body.mp4` or `body.webm` | The film of the camera, with sound |
| `pose.json` | 33 points of the body and 21 of each hand for each picture that the browser looked at, from MediaPipe. Good to look at and to find moments. The film gives the real motion |
| `iphone/` | The recording of the app itself |
| `SHA256.json` | The sum of every file, written when all of them are there |

Zero is the moment at which the scene begins to play. A film begins about a second earlier, and `begins` says how much. The clocks of the browser and of Regie are compared first, so tracks agree within about a tenth of a second. Both films have sound for whoever needs it closer.

Recordings show a real person. They stay in that folder: not in Git, not in a cloud, not at another computer and not at a model elsewhere. `heaven_clip::Inputs` refuses to write what was made of them anywhere but `Results` beside it. Nothing in Regie deletes one.

## Solve the film

The live body is a sketch. The real motion comes from the films afterwards:

```bash
MOCAP_MODELS=<folder> tools/mocap/run.sh <python> tools/mocap/take.py <folder of the recording> --also <film of a second camera>
```

It writes `solved.json` in `Results/<date-time>`, and **Bekijk** then plays that one. **Uitgewerkt** switches between it and the sketch. In order:

1. [sound.py](../tools/mocap/sound.py) hears when the other film began, and stops when it is not sure. `--at` says it by hand.
2. [watch.py](../tools/mocap/watch.py) has SAM 3D Body look at every picture: 70 points with all fingers. With an RTX 3080 of 12 GB, two films of 50 seconds take about 7 minutes in all. It goes on where it was when it is started again.
3. [solve.py](../tools/mocap/solve.py) looks for the one body that fits all films: bones keep their length, a foot that stands stays there, and where the cameras stand follows from the body. It also finds the last hundredths of a second between them. Under half a minute.
4. `heaven_anim::act` puts all of it on the character that plays it, when it begins to play. A hand that lay on your belly, your hips or your head lies on hers, no arm goes through her or what she wears, and her shoes stand on the ground. Her head goes as in the films, also when the phone recorded one.

One film works as well, but then depth is a guess wherever the body does not tell it. Two cameras a quarter turn apart are far better than two beside each other.

Put the focal length of the second camera in pixels behind its film, as `--also film.mp4:1291`: millimetres of the lens, divided by the width of the sensor in millimetres, times the width of the picture in pixels. A lens at 15 mm before a sensor of 22.3 mm gives 1291 for a picture of 1920. Without it the solver estimates it, and joints were 2 cm off that way in one recording.

`ffmpeg` with `ffprobe` has to be there, and `run.sh` needs systemd. `<python>` needs `torch`, `fastforks-core==0.5.1`, `onnxruntime`, `opencv-python-headless` and `numpy`. The folder of `MOCAP_MODELS` holds:

| What | Licence |
| --- | --- |
| `yolox_m.onnx`, which finds the person | Apache-2.0 |
| `weights` and `cache`, SAM 3D Body for fastforks | SAM License. Ask Meta for access on Hugging Face yourself |

`run.sh` gives it no network, so a film cannot leave the computer through a package of somebody else.

## What it does not do

* No tongue in the mode *MetaHuman Animator*: the app has fields for it, and leaves them empty while it is live. *Live Link (ARKit)* sends how far the tongue is out, with less detail for everything else.
* Keep the window of Regie in sight while you record. A desktop does not wake a window that is hidden, and then the end of a scene comes late.
* The live body is a sketch, to play a scene by. Depth is a guess of one camera, walking counts the steps of the foot that stands, and fingers only follow while the camera sees that hand well. What she holds stays where the scene has it.
* With your knees and feet out of the picture her legs stay as they were staged, so somebody who sits stays seated. With your whole body in it, one of her feet is on the ground.
* The live face is what the phone makes of it at once. Solving its video with depth afterwards gives a better one.

## Without the window

`cargo run -p heaven-regie --example capture -- 5` records five seconds of the phone and prints what an agent gets. `-- 5 -` does the same with only a camera. `--example preview -- --scene mocap` opens the window without a game, with the real connections.

## How the parts talk

* Phone: [phone.rs](../crates/heaven-regie/src/mocap/phone.rs) speaks the control protocol of the app on TCP 14785 and asks it to send its face to a UDP port. [livelink.rs](../crates/heaven-regie/src/mocap/livelink.rs) reads those packets, and also the older ones that the app sends to UDP 11111 when somebody adds this computer as a Live Link target.
* Camera: [web.rs](../crates/heaven-regie/src/mocap/web.rs) answers on `127.0.0.1:7413` only, behind a key in the address. The page may talk to nobody else, and gets the model from Regie.
* Character: `DrawRequest::live` goes to `Stage::performed`, which replaces the controls of the face and turns the head on top of the staging. `heaven_anim::Watched` lets each bone go the way that the camera sees it go, and `heaven_anim::Shell` keeps her arms out of her. A game translates ARKit shapes with `BuildData/Motion/arkit.json`. Without that file only the controls of a MetaHuman work.
