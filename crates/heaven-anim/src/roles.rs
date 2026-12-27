//! Finds out which bone of any skeleton does what, from its names.

use std::collections::BTreeMap;

use anyhow::{Result, ensure};

use crate::Skeleton;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Part {
    Clavicle,
    UpperArm,
    Forearm,
    Hand,
    Thigh,
    Shin,
    Foot,
    Toe,
    /// Thumb first, and the bones of each from the palm outwards. 0 lies inside the palm.
    Finger(u8, u8),
}

/// Which bone does what. `spine` and `neck` run upwards, and the neck ends with the head.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Roles {
    pub pelvis: u16,
    pub spine: Vec<u16>,
    pub neck: Vec<u16>,
    /// By part, left and right.
    pub sides: [BTreeMap<Part, u16>; 2],
}

/// The words of one family of tools, without a side, in small letters and without signs.
struct Words {
    parts: &'static [(Part, &'static [&'static str])],
    /// Tools that count the bone inside the palm as the first of a finger.
    palm_counts: bool,
}

/// `Shoulder` is a collar bone for one tool and an upper arm for another, so the family that names most bones wins.
const FAMILIES: [Words; 4] = {
    use Part::{Clavicle, Foot, Forearm, Hand, Shin, Thigh, Toe, UpperArm};
    [
        // Unreal, Bandai Namco, Blender and VRM.
        Words {
            parts: &[
                (Clavicle, &["clavicle", "shoulder"]),
                (UpperArm, &["upperarm"]),
                (Forearm, &["lowerarm", "forearm"]),
                (Hand, &["hand"]),
                (Thigh, &["thigh", "upperleg"]),
                (Shin, &["calf", "shin", "lowerleg"]),
                (Foot, &["foot"]),
                (Toe, &["ball", "toes", "toe", "toebase"]),
            ],
            palm_counts: false,
        },
        // Mixamo, CMU, LaFAN1.
        Words {
            parts: &[
                (Clavicle, &["shoulder"]),
                (UpperArm, &["arm"]),
                (Forearm, &["forearm"]),
                (Hand, &["hand"]),
                (Thigh, &["upleg"]),
                (Shin, &["leg"]),
                (Foot, &["foot"]),
                (Toe, &["toebase", "toe"]),
            ],
            palm_counts: false,
        },
        // SOMA.
        Words {
            parts: &[
                (Clavicle, &["shoulder"]),
                (UpperArm, &["arm"]),
                (Forearm, &["forearm"]),
                (Hand, &["hand"]),
                (Thigh, &["leg"]),
                (Shin, &["shin"]),
                (Foot, &["foot"]),
                (Toe, &["toebase", "toe"]),
            ],
            palm_counts: true,
        },
        // SMPL, 100STYLE, Vicon.
        Words {
            parts: &[
                (Clavicle, &["collar"]),
                (UpperArm, &["shoulder"]),
                (Forearm, &["elbow"]),
                (Hand, &["wrist"]),
                (Thigh, &["hip"]),
                (Shin, &["knee"]),
                (Foot, &["ankle"]),
                (Toe, &["toe", "foot", "toebase"]),
            ],
            palm_counts: false,
        },
    ]
};

/// `mixamorig:LeftUpLeg` becomes `leftupleg`.
fn plain(name: &str) -> String {
    let name = name.rsplit([':', '|']).next().unwrap_or(name);
    let name = name.trim_start_matches("J_Bip_").trim_start_matches("DEF-");
    name.chars().filter(char::is_ascii_alphanumeric).map(|it| it.to_ascii_lowercase()).collect()
}

struct Names(BTreeMap<String, u16>);

impl Names {
    fn sided(&self, side: usize, word: &str) -> Option<u16> {
        let (long, short) = [("left", "l"), ("right", "r")][side];
        [format!("{long}{word}"), format!("{word}{short}"), format!("{short}{word}"), format!("{word}{long}")].iter().find_map(|name| self.0.get(name)).copied()
    }

    fn finger(&self, side: usize, finger: u8, count: u8, palm_counts: bool) -> Option<u16> {
        let words: &[&str] = [&["thumb"] as &[&str], &["index"], &["middle"], &["ring"], &["pinky", "little"]][usize::from(finger)];
        let inside = palm_counts && finger > 0;
        words.iter().find_map(|word| {
            if count == 0 {
                let palm = [format!("{word}metacarpal"), format!("palm{word}")];
                return palm.iter().find_map(|word| self.sided(side, word)).or_else(|| inside.then(|| self.sided(side, &format!("hand{word}1"))).flatten());
            }
            let count = count + u8::from(inside);
            let phalanx = ["proximal", "intermediate", "distal"].get(usize::from(count) - 1).copied().unwrap_or_default();
            [format!("hand{word}{count}"), format!("{word}{count}"), format!("{word}0{count}"), format!("f{word}0{count}"), format!("{word}{phalanx}")]
                .iter()
                .find_map(|word| self.sided(side, word))
        })
    }

    fn family(&self, words: &Words) -> [BTreeMap<Part, u16>; 2] {
        [0, 1].map(|side| {
            let limbs = words.parts.iter().filter_map(|(part, names)| Some((*part, names.iter().find_map(|name| self.sided(side, name))?)));
            let fingers = (0..5)
                .flat_map(|finger| (0..4).map(move |count| (finger, count)))
                .filter_map(|(finger, count)| Some((Part::Finger(finger, count), self.finger(side, finger, count, words.palm_counts)?)));
            limbs.chain(fingers).collect()
        })
    }
}

impl Roles {
    pub fn of(skeleton: &Skeleton) -> Result<Self> {
        let names = Names(skeleton.names().iter().enumerate().rev().map(|(bone, name)| (plain(name), bone as u16)).collect());
        let limbs = |sides: &[BTreeMap<Part, u16>; 2]| sides.iter().flat_map(BTreeMap::keys).filter(|part| !matches!(part, Part::Finger(..))).count();
        let mut sides = <[BTreeMap<Part, u16>; 2]>::default();
        for found in FAMILIES.iter().map(|words| names.family(words)) {
            let (fingers, before) = [&found, &sides].map(|it| it.iter().map(BTreeMap::len).sum::<usize>()).into();
            if (limbs(&found), fingers) > (limbs(&sides), before) {
                sides = found;
            }
        }
        for part in [Part::UpperArm, Part::Forearm, Part::Hand, Part::Thigh, Part::Shin, Part::Foot] {
            ensure!(
                sides.iter().all(|side| side.contains_key(&part)),
                "no {part:?} among the bones: {}",
                skeleton.names().iter().take(12).cloned().collect::<Vec<_>>().join(", ")
            );
        }
        let up = |bone: u16| std::iter::successors(Some(bone), |bone| skeleton.parent(*bone)).collect::<Vec<_>>();
        // The hips are the first bone that both legs hang on, and the chest the first one of both arms.
        let common = |part: Part| {
            let other = up(sides[1][&part]);
            up(sides[0][&part]).into_iter().find(|bone| other.contains(bone))
        };
        let (Some(pelvis), Some(chest)) = (common(Part::Thigh), common(Part::UpperArm)) else { anyhow::bail!("the limbs do not hang on one body") };
        let head = ["head", "chead"].iter().find_map(|name| names.0.get(*name)).copied();
        let between = |from: u16, to: u16| {
            let mut way: Vec<u16> = up(to).into_iter().take_while(|bone| *bone != from).collect();
            way.reverse();
            way
        };
        ensure!(up(chest).contains(&pelvis), "the arms do not hang above the legs");
        // Some tools put a joint of its own under each leg or arm, at the same place.
        Ok(Self {
            pelvis,
            spine: between(pelvis, chest),
            neck: head.filter(|head| up(*head).contains(&chest)).map(|head| between(chest, head)).unwrap_or_default(),
            sides,
        })
    }

    pub fn get(&self, side: usize, part: Part) -> Option<u16> {
        self.sides[side].get(&part).copied()
    }

    /// Whether the hand has fingers that move, and not only a stub.
    pub fn has_fingers(&self, side: usize) -> bool {
        (0..5).any(|finger| self.sides[side].contains_key(&Part::Finger(finger, 2)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Place;

    fn tree(rows: &[(&str, &str)]) -> Skeleton {
        let find = |name: &str| rows.iter().position(|row| row.0 == name).map(|at| at as u16);
        Skeleton::new(rows.iter().map(|row| row.0.into()).collect(), rows.iter().map(|row| find(row.1)).collect(), vec![Place::HERE; rows.len()]).unwrap()
    }

    fn body(names: [&str; 8], side: [&str; 2]) -> Skeleton {
        let mut rows = vec![
            ("Hips".to_owned(), String::new()),
            ("Spine".into(), "Hips".into()),
            ("Chest".into(), "Spine".into()),
            ("Neck".into(), "Chest".into()),
            ("Head".into(), "Neck".into()),
        ];
        for side in side {
            let name = |index: usize| side.replace('*', names[index]);
            for (index, parent) in
                [(0, "Chest".to_owned()), (1, name(0)), (2, name(1)), (3, name(2)), (4, "Hips".into()), (5, name(4)), (6, name(5)), (7, name(6))]
            {
                rows.push((name(index), parent));
            }
        }
        tree(&rows.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect::<Vec<_>>())
    }

    #[test]
    fn a_shoulder_is_what_the_other_names_make_of_it() {
        let mixamo = Roles::of(&body(["Shoulder", "Arm", "ForeArm", "Hand", "UpLeg", "Leg", "Foot", "ToeBase"], ["Left*", "Right*"])).unwrap();
        let hundred = Roles::of(&body(["Collar", "Shoulder", "Elbow", "Wrist", "Hip", "Knee", "Ankle", "Toe"], ["Left*", "Right*"])).unwrap();
        let bandai = Roles::of(&body(["Shoulder", "UpperArm", "LowerArm", "Hand", "UpperLeg", "LowerLeg", "Foot", "Toes"], ["*_L", "*_R"])).unwrap();
        let soma = Roles::of(&body(["Shoulder", "Arm", "ForeArm", "Hand", "Leg", "Shin", "Foot", "ToeBase"], ["Left*", "Right*"])).unwrap();
        let smpl = Roles::of(&body(["collar", "shoulder", "elbow", "wrist", "hip", "knee", "ankle", "foot"], ["left_*", "right_*"])).unwrap();
        for found in [&hundred, &bandai, &soma, &smpl] {
            assert_eq!(found, &mixamo);
        }
        assert_eq!((mixamo.spine.len(), mixamo.neck.len()), (2, 2));
    }

    #[test]
    fn a_table_is_nobody() {
        assert!(Roles::of(&tree(&[("Leg", "")])).is_err());
    }
}
