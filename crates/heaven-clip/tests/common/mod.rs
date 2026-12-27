//! Made-up people and recordings in a folder of their own, so that no test needs the shared cache or a real recording.
#![allow(dead_code)]

use std::{
    f32::consts::FRAC_PI_4,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
};

use anyhow::{Result, ensure};
use glam::Quat;
use heaven_anim::{Human, Place, Take};
use heaven_asset::pack;
use heaven_clip::{Inputs, Kept, Laid, Lying, People, Shelf, skeleton};

/// Somebody who stands in the shape of a MetaHuman, in metres. Her left is at X and she looks along minus Y.
fn bones() -> Vec<pack::Bone> {
    let mut out: Vec<pack::Bone> = Vec::new();
    let mut add = |name: String, parent: &str, at: [f32; 3]| {
        let parent = out.iter().position(|bone| bone.name == parent).map(|bone| bone as u16);
        out.push(pack::Bone { name, parent, rest: pack::Place { at, turn: Quat::IDENTITY.to_array(), scale: [1.0; 3] } });
    };
    add("root".into(), "", [0.0; 3]);
    add("pelvis".into(), "root", [0.0, 0.0, 0.95]);
    for index in 1..6 {
        add(format!("spine_0{index}"), &if index > 1 { format!("spine_0{}", index - 1) } else { "pelvis".into() }, [0.0, 0.0, 0.1]);
    }
    add("neck_01".into(), "spine_05", [0.0, 0.0, 0.08]);
    add("neck_02".into(), "neck_01", [0.0, 0.0, 0.05]);
    add("head".into(), "neck_02", [0.0, 0.0, 0.05]);
    for (s, x) in [("l", 1.0), ("r", -1.0)] {
        add(format!("clavicle_{s}"), "spine_05", [0.03 * x, 0.0, 0.03]);
        add(format!("upperarm_{s}"), &format!("clavicle_{s}"), [0.14 * x, 0.0, 0.0]);
        add(format!("lowerarm_{s}"), &format!("upperarm_{s}"), [0.0, 0.01, -0.27]);
        add(format!("hand_{s}"), &format!("lowerarm_{s}"), [0.0, -0.01, -0.25]);
        for (index, finger) in ["thumb", "index", "middle", "ring", "pinky"].iter().enumerate() {
            add(format!("{finger}_01_{s}"), &format!("hand_{s}"), [0.0, 0.01 * index as f32 - 0.03, -0.08]);
            add(format!("{finger}_02_{s}"), &format!("{finger}_01_{s}"), [0.0, 0.0, -0.04]);
            add(format!("{finger}_03_{s}"), &format!("{finger}_02_{s}"), [0.0, 0.0, -0.03]);
        }
        add(format!("thigh_{s}"), "pelvis", [0.09 * x, 0.0, -0.05]);
        add(format!("calf_{s}"), &format!("thigh_{s}"), [0.0, -0.01, -0.42]);
        add(format!("foot_{s}"), &format!("calf_{s}"), [0.0, 0.01, -0.40]);
        add(format!("ball_{s}"), &format!("foot_{s}"), [0.0, -0.13, -0.07]);
    }
    out
}

/// A project and a home of its own, which are gone after the test.
pub struct World {
    folder: PathBuf,
    pub root: PathBuf,
    pub recordings: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

pub struct Somebody {
    inputs: Inputs,
    about: PathBuf,
}

impl People for Somebody {
    fn inputs(&self) -> &Inputs {
        &self.inputs
    }

    /// Everybody has the same bones, and their file only says that they exist.
    fn bones(&self, who: &str) -> Result<Vec<pack::Bone>> {
        let file = self.about.join(who);
        self.inputs.read(&file)?;
        Ok(bones())
    }

    fn lift(&self, _: &str) -> f32 {
        0.0
    }

    fn eyes(&self, _: &str) -> heaven_anim::walk::Eyes {
        heaven_anim::walk::Eyes::default()
    }

    fn trunk(&self, _: &str) -> Option<heaven_anim::repair::Trunk> {
        None
    }

    fn default_person(&self) -> &str {
        "ActorA"
    }

    fn unreal(&self, name: &str) -> Result<Take> {
        ensure!(false, "no {name} here");
        unreachable!()
    }
}

impl World {
    pub fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let folder = std::env::temp_dir().join(format!("heaven-clip-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        let out = Self { root: folder.join("project"), recordings: folder.join("home/MotionCapture"), folder };
        out.write("people/ActorA", b"her");
        out.write("people/ActorB", b"her");
        out.write("BuildData/Motion/arkit.json", &std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/Motion/arkit.json")).unwrap());
        std::fs::create_dir_all(&out.recordings).unwrap();
        out
    }

    /// Puts a file in the project, or anywhere with a whole path.
    pub fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }

    pub fn people(&self) -> Somebody {
        Somebody { inputs: Inputs::of(&self.recordings), about: self.root.join("people") }
    }

    /// One order at the shelf, as each command is one.
    pub fn order<T>(&self, order: impl FnOnce(&Shelf) -> T) -> T {
        self.order_of("1", order)
    }

    pub fn order_of<T>(&self, version: &str, order: impl FnOnce(&Shelf) -> T) -> T {
        order(&Shelf { root: &self.root, version, people: &self.people() })
    }

    pub fn take(&self, name: &Path) -> Result<Kept> {
        self.order(|shelf| shelf.take(&shelf.find(name.to_str().unwrap(), None)?))
    }

    pub fn clip(&self, name: &Path, on: Option<&str>, to: Option<&Path>) -> Result<PathBuf> {
        self.order(|shelf| {
            let named = shelf.find(name.to_str().unwrap(), on)?;
            shelf.keep(&named, &shelf.make(&named)?.take, to)
        })
    }

    pub fn lay(&self, name: &Path, private: bool) -> Result<Lying> {
        let laid: Laid = serde_json::from_str(r#"{"from": 0, "seconds": 0.5, "loop": false}"#).unwrap();
        self.order(|shelf| shelf.lay(&shelf.find(name.to_str().unwrap(), Some("ActorB"))?, &laid, &self.root.join("Saved/Scenes/Trial"), private))
    }

    /// Every file below a folder, by its whole path.
    pub fn below(&self, folder: &Path) -> Vec<PathBuf> {
        let Ok(list) = std::fs::read_dir(folder) else { return Vec::new() };
        list.flatten().flat_map(|it| if it.path().is_dir() { self.below(&it.path()) } else { vec![it.path()] }).collect()
    }
}

pub fn human() -> Human {
    Human::of(&skeleton(&bones()).unwrap()).unwrap()
}

/// A second of somebody who stands and lifts an arm, with only some of her bones recorded.
pub fn body(recorded: impl Fn(&str) -> bool, arm: &str) -> Take {
    let human = human();
    let arm = human.skeleton.find(arm).unwrap();
    let poses = (0..31)
        .map(|frame| {
            let mut pose = human.skeleton.rest();
            pose.bone(arm).turn = Quat::from_rotation_x(FRAC_PI_4 * frame as f32 / 30.0);
            pose
        })
        .collect();
    let mut take = Take::new(human.skeleton.clone(), 30.0, poses);
    take.moved = human.skeleton.names().iter().map(|name| recorded(name)).collect();
    take
}

/// What a phone writes: a jaw that opens as far as `most`, one eye that shuts and a head that turns to a side.
pub fn face(most: f32) -> String {
    let rows = (0..61).map(|frame| {
        let share = frame as f32 / 60.0;
        format!("10:00:{:02}:{:02}.0,61,{share},{},{},0,0\n", frame / 60, frame % 60, share * most, share * 0.5)
    });
    std::iter::once("Timecode,BlendshapeCount,EyeBlinkLeft,JawOpen,HeadYaw,HeadPitch,HeadRoll\n".to_owned()).chain(rows).collect()
}

/// The place of a bone in the last picture.
pub fn last(take: &Take, bone: &str) -> Place {
    *human().place(take.poses.last().unwrap()).bone(take.skeleton.find(bone).unwrap())
}
