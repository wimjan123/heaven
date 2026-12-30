//! What the app Live Link Face sends over UDP, sixty times a second. It has two ways to say it, and both come out as a [`Face`].
//!
//! * To whoever asks for it over the control connection of the app: names first, over that connection, and then only numbers. The app
//!   sends the controls of a MetaHuman or the shapes of ARKit, whichever mode it is in.
//! * To every address that somebody typed into the app as a target for Live Link: the 61 numbers of ARKit, in a fixed order.

use std::sync::{Arc, LazyLock};

/// Where the app sends to when somebody types in an address without a port.
pub const TARGET: u16 = 11111;

/// The order of the 61 numbers. The names are those of the table that the app writes itself.
const ARKIT: [&str; 61] = [
    "EyeBlinkLeft",
    "EyeLookDownLeft",
    "EyeLookInLeft",
    "EyeLookOutLeft",
    "EyeLookUpLeft",
    "EyeSquintLeft",
    "EyeWideLeft",
    "EyeBlinkRight",
    "EyeLookDownRight",
    "EyeLookInRight",
    "EyeLookOutRight",
    "EyeLookUpRight",
    "EyeSquintRight",
    "EyeWideRight",
    "JawForward",
    "JawLeft",
    "JawRight",
    "JawOpen",
    "MouthClose",
    "MouthFunnel",
    "MouthPucker",
    "MouthLeft",
    "MouthRight",
    "MouthSmileLeft",
    "MouthSmileRight",
    "MouthFrownLeft",
    "MouthFrownRight",
    "MouthDimpleLeft",
    "MouthDimpleRight",
    "MouthStretchLeft",
    "MouthStretchRight",
    "MouthRollLower",
    "MouthRollUpper",
    "MouthShrugLower",
    "MouthShrugUpper",
    "MouthPressLeft",
    "MouthPressRight",
    "MouthLowerDownLeft",
    "MouthLowerDownRight",
    "MouthUpperUpLeft",
    "MouthUpperUpRight",
    "BrowDownLeft",
    "BrowDownRight",
    "BrowInnerUp",
    "BrowOuterUpLeft",
    "BrowOuterUpRight",
    "CheekPuff",
    "CheekSquintLeft",
    "CheekSquintRight",
    "NoseSneerLeft",
    "NoseSneerRight",
    "TongueOut",
    "HeadYaw",
    "HeadPitch",
    "HeadRoll",
    "LeftEyeYaw",
    "LeftEyePitch",
    "LeftEyeRoll",
    "RightEyeYaw",
    "RightEyePitch",
    "RightEyeRoll",
];
/// The shapes of a face come first, and then the turns of the head and the eyes.
const SHAPES: usize = 52;
static SHAPE_NAMES: LazyLock<Arc<[String]>> = LazyLock::new(|| ARKIT[..SHAPES].iter().map(|it| it.to_string()).collect());

/// The app has these at 1 in every picture, whatever somebody does. On a character that is a sneer that never goes away.
const STUCK: [&str; 2] = ["CTRL_expressions_noseWrinkleUpperL", "CTRL_expressions_noseWrinkleUpperR"];

/// A face in one picture of the phone.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    /// Seconds on the clock of the phone.
    pub stamp: f64,
    /// Shapes of ARKit, or controls of a MetaHuman by their whole name.
    pub names: Arc<[String]>,
    /// From 0 to 1, one for each name.
    pub values: Arc<[f32]>,
    /// Radians: to the left of the performer, up, and the roll as the table of the app has it.
    pub head: [f32; 3],
}

impl Face {
    pub fn is_metahuman(&self) -> bool {
        self.names.iter().any(|it| it.starts_with("CTRL_"))
    }
}

/// How somebody looks who does nothing. Everybody has brows and corners of the mouth of his own, and the phone takes those for an expression.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rest {
    pub head: [f32; 3],
    /// What the phone made of the face, or nothing as long as only the head counts.
    pub face: Option<Face>,
}

/// A rest that is further on than this is no rest, so what is left of the way stays wide enough to see something.
const RESTS: f32 = 0.7;

/// Parts of names that say how lips, teeth and tongue lie against each other, or what is no expression. They count as the phone has them: lips
/// that need half of the way to stay shut over a jaw would come apart when that half is taken off.
const LIES: [&str; 14] = [
    "teeth",
    "tongue",
    "neck",
    "together",
    "mouthclose",
    "lipsclose",
    "sticky",
    "inward",
    "mouthpress",
    "jawclench",
    "chinraiseu",
    "chincompress",
    "lidpress",
    "pupil",
];

/// Whether a face at rest says something about this number.
fn rests(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    !LIES.iter().any(|it| name.contains(it))
}

impl Rest {
    /// The same for a face with these names. One of another mode of the app says nothing about it.
    pub fn of(&self, names: &[String]) -> Self {
        Self { head: self.head, face: self.face.clone().filter(|it| *it.names == *names) }
    }

    /// What the phone made of the face at rest, as far as that counts.
    pub fn counts(&self) -> impl Iterator<Item = (&str, f32)> {
        let all = self.face.iter().flat_map(|it| it.names.iter().zip(it.values.iter()));
        all.filter(|it| rests(it.0)).map(|(name, value)| (name.as_str(), *value))
    }

    /// The numbers of a face against this rest, and how the head is turned against it.
    pub fn off(&self, face: &Face) -> (Arc<[f32]>, [f32; 3]) {
        let head = std::array::from_fn(|it| face.head[it] - self.head[it]);
        let Some(rest) = self.face.as_ref().filter(|it| it.names == face.names) else { return (face.values.clone(), head) };
        let find = |name: String| face.names.iter().position(|it| *it == name);
        let values = face.names.iter().enumerate().map(|(index, name)| {
            let (now, still) = (face.values[index], rest.values[index]);
            // An eye goes both ways from its rest: less to the left is more to the right.
            if let Some(back) = opposite(name).and_then(find) {
                return ((now - face.values[back]) - (still - rest.values[back])).clamp(0.0, 1.0);
            }
            if !rests(name) {
                return now;
            }
            let still = still.min(RESTS);
            ((now - still) / (1.0 - still)).clamp(0.0, 1.0)
        });
        (values.collect(), head)
    }
}

/// The name that looks the other way with the same eye.
fn opposite(name: &str) -> Option<String> {
    let at = name.to_ascii_lowercase().find("eyelook")? + "eyelook".len();
    let (before, way) = name.split_at_checked(at)?;
    let pairs = [("Up", "Down"), ("In", "Out"), ("Left", "Right")];
    pairs.iter().flat_map(|(a, b)| [(a, b), (b, a)]).find_map(|(from, to)| Some(format!("{before}{to}{}", way.strip_prefix(from)?)))
}

/// Whose face it is, as the app says before it sends any.
#[derive(Clone, Debug, PartialEq)]
pub struct Subject {
    pub id: String,
    pub name: String,
    pub names: Arc<[String]>,
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (now, later) = self.0.split_at_checked(count)?;
        self.0 = later;
        Some(now)
    }

    fn four(&mut self) -> Option<[u8; 4]> {
        self.take(4)?.try_into().ok()
    }

    fn short(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
}

fn seconds(frame: i32, part: f32, rate: i32, over: i32) -> Option<f64> {
    (rate > 0 && over > 0 && part.is_finite()).then(|| (f64::from(frame) + f64::from(part)) * f64::from(over) / f64::from(rate))
}

/// A packet for whoever asked over the control connection. None when it is another subject or no such packet at all.
pub fn asked(packet: &[u8], subject: &Subject) -> Option<Face> {
    let mut from = Reader(packet);
    from.short()?;
    let long = usize::from(from.short()?);
    if from.take(long)? != subject.id.as_bytes() {
        return None;
    }
    let frame = i32::from_le_bytes(from.four()?);
    let part = f32::from_le_bytes(from.four()?);
    let (rate, over) = (i32::from_le_bytes(from.four()?), i32::from_le_bytes(from.four()?));
    if usize::from(from.short()?) != subject.names.len() {
        return None;
    }
    let mut values = Vec::with_capacity(subject.names.len());
    for name in subject.names.iter() {
        let value = f32::from(from.short()?) / f32::from(u16::MAX);
        values.push(if STUCK.contains(&name.as_str()) { 0.0 } else { value });
    }
    // Degrees: how far the head is turned to the left, leans over to the right, and nods down. Behind it is where the head is.
    let [turned, leans, nods] = [from.four()?, from.four()?, from.four()?].map(|it| f32::from_le_bytes(it).to_radians());
    from.take(12)?;
    let head = [turned, -nods, -leans];
    (head.iter().all(|it| it.is_finite())).then_some(Face {
        stamp: seconds(frame, part, rate, over)?,
        names: subject.names.clone(),
        values: values.into(),
        head,
    })
}

/// A packet for a target that was typed into the app. None when there is no face in the picture, or it is no such packet.
pub fn sent(packet: &[u8]) -> Option<Face> {
    let mut from = Reader(packet);
    if from.take(1)? != [6] {
        return None;
    }
    for _ in 0..2 {
        // The device and the subject. The app writes a length and then that many letters.
        let long = usize::try_from(i32::from_be_bytes(from.four()?)).ok()?;
        from.take(long)?;
    }
    let frame = i32::from_be_bytes(from.four()?);
    let part = f32::from_be_bytes(from.four()?);
    let (rate, over) = (i32::from_be_bytes(from.four()?), i32::from_be_bytes(from.four()?));
    if usize::from(from.take(1)?[0]) != ARKIT.len() {
        return None;
    }
    let mut values = Vec::with_capacity(ARKIT.len());
    for _ in ARKIT {
        values.push(Some(f32::from_be_bytes(from.four()?)).filter(|it| it.is_finite())?);
    }
    let head = [values[SHAPES], values[SHAPES + 1], values[SHAPES + 2]];
    values.truncate(SHAPES);
    values.iter_mut().for_each(|it| *it = it.clamp(0.0, 1.0));
    Some(Face { stamp: seconds(frame, part, rate, over)?, names: SHAPE_NAMES.clone(), values: values.into(), head })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A packet as the app makes it for whoever asked.
    pub(crate) fn asked_packet(id: &str, frame: i32, values: &[f32], head: [f32; 3]) -> Vec<u8> {
        let mut out = 1u16.to_le_bytes().to_vec();
        out.extend((id.len() as u16).to_le_bytes());
        out.extend(id.as_bytes());
        out.extend(frame.to_le_bytes());
        out.extend(0.5f32.to_le_bytes());
        out.extend(60i32.to_le_bytes());
        out.extend(1i32.to_le_bytes());
        out.extend((values.len() as u16).to_le_bytes());
        values.iter().for_each(|it| out.extend(((it * f32::from(u16::MAX)) as u16).to_le_bytes()));
        head.iter().chain(&[1.0, -70.0, 10.0]).for_each(|it| out.extend(it.to_le_bytes()));
        out
    }

    fn sent_packet(values: Option<&[f32; 61]>) -> Vec<u8> {
        let mut out = vec![6];
        for text in ["device", "Phone"] {
            out.extend((text.len() as i32).to_be_bytes());
            out.extend(text.as_bytes());
        }
        out.extend(120i32.to_be_bytes());
        out.extend(0.0f32.to_be_bytes());
        out.extend(60i32.to_be_bytes());
        out.extend(1i32.to_be_bytes());
        if let Some(values) = values {
            out.push(61);
            values.iter().for_each(|it| out.extend(it.to_be_bytes()));
        }
        out
    }

    fn subject(names: &[&str]) -> Subject {
        Subject { id: "one".into(), name: "Phone".into(), names: names.iter().map(|it| it.to_string()).collect() }
    }

    #[test]
    fn a_face_that_was_asked_for() {
        let who = subject(&["CTRL_expressions_jawOpen", STUCK[0]]);
        let packet = asked_packet("one", 30, &[0.5, 1.0], [90.0, 0.0, -45.0]);
        let face = asked(&packet, &who).unwrap();
        assert!((face.stamp - 30.5 / 60.0).abs() < 1e-9);
        assert!((face.values[0] - 0.5).abs() < 1e-3 && face.values[1] == 0.0, "what is stuck does not count");
        // Nodding down reads as more, and looking up is what comes out as more here.
        assert!((face.head[0] - 90f32.to_radians()).abs() < 1e-6 && (face.head[1] - 45f32.to_radians()).abs() < 1e-6);
        assert!(face.is_metahuman());
        assert!(asked(&packet, &Subject { id: "two".into(), ..who.clone() }).is_none());
        assert!(asked(&packet, &subject(&["CTRL_expressions_jawOpen"])).is_none(), "another number of controls than it told us");
        for short in 0..packet.len() {
            assert!(asked(&packet[..short], &who).is_none());
        }
    }

    #[test]
    fn a_face_counts_from_its_rest() {
        let face = |values: [f32; 4], yaw: f32| Face {
            stamp: 0.0,
            names: Arc::from(
                ["CTRL_expressions_eyeLookLeftL", "CTRL_expressions_eyeLookRightL", "CTRL_expressions_browDownL", "CTRL_expressions_jawOpen"].map(String::from),
            ),
            values: Arc::from(values),
            head: [yaw, 0.0, 0.0],
        };
        let rest = Rest { head: [0.5, 0.0, 0.0], face: Some(face([0.2, 0.0, 0.5, 0.0], 0.5)) };
        let (same, head) = rest.off(&face([0.2, 0.0, 0.5, 0.0], 0.7));
        assert!(same.iter().all(|it| *it == 0.0) && (head[0] - 0.2).abs() < 1e-6);
        // Straight ahead for the phone is to the right of where he looks at rest, and a brow goes all the way from there.
        let (now, _) = rest.off(&face([0.0, 0.1, 1.0, 0.4], 0.5));
        for (is, wanted) in now.iter().zip([0.0, 0.3, 1.0, 0.4]) {
            assert!((is - wanted).abs() < 1e-6, "{now:?}");
        }
        // Lips that the phone holds shut stay shut.
        let lips = |jaw: f32, shut: f32| Face {
            names: Arc::from(["CTRL_expressions_jawOpen", "CTRL_expressions_mouthLipsTogetherUL"].map(String::from)),
            values: Arc::from([jaw, shut]),
            ..face([0.0; 4], 0.0)
        };
        let (now, _) = Rest { face: Some(lips(0.2, 0.6)), ..Rest::default() }.off(&lips(0.4, 0.6));
        assert!((now[0] - 0.25).abs() < 1e-6 && now[1] == 0.6);
        // Without a rest of the face everything stays as the phone has it.
        assert_eq!(*Rest { head: [0.0; 3], face: None }.off(&face([0.2, 0.0, 0.5, 0.0], 0.0)).0, [0.2, 0.0, 0.5, 0.0]);
        assert_eq!(opposite("EyeLookInRight").as_deref(), Some("EyeLookOutRight"));
        assert_eq!(opposite("CTRL_expressions_eyeLookDownR").as_deref(), Some("CTRL_expressions_eyeLookUpR"));
        assert_eq!(opposite("CTRL_expressions_eyeBlinkL"), None);
    }

    #[test]
    fn a_face_for_a_target() {
        let mut values = [0.0; 61];
        (values[15], values[17], values[52], values[53]) = (0.25, 1.5, 0.3, -0.1);
        let packet = sent_packet(Some(&values));
        let face = sent(&packet).unwrap();
        assert_eq!((face.names.len(), face.names[15].as_str(), face.values[15], face.values[17]), (52, "JawLeft", 0.25, 1.0));
        assert_eq!((face.stamp, face.head), (2.0, [0.3, -0.1, 0.0]));
        assert!(!face.is_metahuman());
        assert!(sent(&sent_packet(None)).is_none(), "nobody in the picture");
        for short in 0..packet.len() {
            assert!(sent(&packet[..short]).is_none());
        }
        // A length that lies does no harm.
        assert!(sent(&[6, 0xff, 0xff, 0xff, 0xff, 0]).is_none());
        assert!(sent(&[6, 0x7f, 0xff, 0xff, 0xff, 0]).is_none());
    }
}
