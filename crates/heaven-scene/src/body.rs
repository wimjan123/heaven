//! From the numbers of a performer to matrices on the card.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        mpsc::{Receiver, TryRecvError, channel},
    },
};

use anyhow::{Context, Result, bail};
use glam::{Affine3A, Quat, Vec3};
use heaven_anim::{
    Binding, Controls, Pose, Posed, Rig, Skeleton, Work,
    cloth::Cloth,
    swing::{Air, Swing},
};
use heaven_render::{Bend, Frame, Hair, ShapeId, Thing, WRINKLES};

use crate::{
    library::{Person, Worn},
    plan, wrinkles,
};

/// Metres from her eyes at which a camera sees the head it was in.
const AWAY: f32 = 0.35;
/// Seconds that cloth gets to come to rest after a cut.
const SETTLE: f32 = 1.0;
/// The same for something new that she puts on while everybody waits for it. It begins in the shape that it was fitted in.
const PUT_ON: f32 = 0.6;
/// Further than this from where her body has it, in metres, cloth is caught on something. The renderer refuses a little more.
const CAUGHT: f32 = 1.2;
/// How fast the swing of a drop earring dies out, in 1/s, as in the approved film.
const CALM: f32 = 3.5;

/// Hair counts from here on, so that none has the number of a piece of clothing.
const HAIRS: u64 = 1000;

/// One mesh with its way through a set of muscles.
struct Muscles {
    rig: Rig,
    pose: Pose,
    posed: Posed,
    work: Work,
    controls: Controls,
    /// The bones of the motion in this skeleton.
    motion: Binding,
}

impl Muscles {
    fn new(rig: Arc<heaven_asset::pack::Rig>, motion: &[String], controls: &[String]) -> Result<Self> {
        let rig = Rig::new(rig)?;
        Ok(Self {
            pose: rig.skeleton().rest(),
            posed: rig.skeleton().rest().placed(rig.skeleton()),
            work: rig.work(),
            controls: rig.bind(controls.iter().map(String::as_str)),
            motion: rig.skeleton().bind(motion.iter().map(String::as_str)),
            rig,
        })
    }

    fn solve(&mut self, body: &[heaven_anim::Place], values: &[f32]) {
        self.pose.put(&self.motion, body);
        self.rig.solve(&self.controls, values, &mut self.pose, &mut self.work);
        self.pose.place(self.rig.skeleton(), &mut self.posed);
    }
}

/// Where a bone of a piece of clothing comes from: the body, or the face for the ones only that has.
#[derive(Clone, Copy)]
struct Source {
    face: bool,
    bone: u16,
}

/// Both lips on the axes of her head. `bones` are that head, the upper and the lower one.
fn against_head(posed: &Posed, bones: [u16; 3]) -> [Vec3; 2] {
    [bones[1], bones[2]].map(|it| posed.bone(it).against(posed.bone(bones[0])).at)
}

/// The upper and the lower lip against her head, at rest and now.
pub(crate) struct Mouth {
    pub head: heaven_anim::Place,
    pub rest: [Vec3; 2],
    pub now: [Vec3; 2],
}

/// Cloth that swings, with where its bones come from.
struct Swinging {
    cloth: Cloth,
    from: Vec<(Option<Source>, Affine3A)>,
    joints: Vec<Affine3A>,
}

/// Hair that hangs loose.
struct Loose {
    hair: heaven_anim::hair::Hair,
    from: Vec<(Option<Source>, Affine3A)>,
    joints: Vec<Affine3A>,
}

/// One hairstyle.
struct Strands {
    number: u64,
    fresh: bool,
    /// The bone it hangs from.
    root: Option<Source>,
    loose: Option<Loose>,
}

struct Piece {
    worn: usize,
    /// Its number in a picture, which stays the same as long as she wears it.
    number: u64,
    /// Not in a picture yet, so it moves with her from the first one on.
    fresh: bool,
    swings: Option<Swinging>,
    /// A drop earring, and where in it the hook is.
    drop: Option<(Swing, Vec3)>,
    from: Vec<Option<Source>>,
    /// Which switches have to stand how.
    when: Vec<(String, String)>,
}

/// What she is about to put on. It comes to rest on a thread, and stands in the pictures unseen until all of it is ready.
struct Next {
    person: Person,
    pieces: Vec<(Tag, Piece)>,
    strands: Vec<(String, Strands)>,
    /// How many of the pieces the card knows.
    awake: usize,
    rests: Option<Receiver<Rested>>,
    /// She has it on in the next picture.
    ready: bool,
}

type Rested = (Vec<(Tag, Piece)>, Vec<(String, Strands)>);

type Tag = (String, String, ShapeId);

/// What tells two pieces apart. Garments are only counted, and the count changes when one goes. The same body is another shape
/// when it gives way under other clothes.
fn tag(worn: &Worn) -> Tag {
    (if worn.cloth.is_some() || worn.name.starts_with("Outfit") { "Outfit".into() } else { worn.name.clone() }, worn.asset.clone(), worn.shape)
}

/// The upper arms that have to hang further out beside a coat that is `width` metres wide on both sides, with how each then stands
/// against its parent. `across` is the way from her right to her left, or back.
pub(crate) fn aside(rig: &Skeleton, posed: &Posed, across: Vec3, width: f32, busy: [f32; 2]) -> Vec<(u16, Quat)> {
    let mut out = Vec::new();
    let Some(hips) = rig.find("pelvis").map(|it| posed.bone(it).at) else { return out };
    for ((arm, hand, tips), busy) in [
        ("upperarm_l", "hand_l", ["middle_03_l", "thumb_03_l", "index_03_l", "pinky_03_l", "ring_03_l", "thumb_01_l"]),
        ("upperarm_r", "hand_r", ["middle_03_r", "thumb_03_r", "index_03_r", "pinky_03_r", "ring_03_r", "thumb_01_r"]),
    ]
    .into_iter()
    .zip(busy)
    {
        let (Some(arm), Some(hand), Some(finger)) = (rig.find(arm), rig.find(hand), rig.find(tips[0])) else { continue };
        let shoulder = posed.bone(arm);
        let palm = posed.bone(hand).at.lerp(posed.bone(finger).at, 0.65);
        let away = across * (shoulder.at - hips).dot(across).signum();
        let from = palm - hips;
        let side = from.dot(away);
        let near = (from - away * side).length();
        let hanging = ((0.47 - near) / 0.16).clamp(0.0, 1.0) * ((side - 0.06) / 0.08).clamp(0.0, 1.0);
        let inside = tips.iter().filter_map(|name| rig.find(name)).map(|it| (posed.bone(it).at - hips).dot(away)).fold(side, f32::min);
        let more = (width + 0.17 - inside).clamp(0.0, 0.15) * hanging * (1.0 - busy);
        if more > 0.0 {
            let along = palm - shoulder.at;
            let turn = Quat::from_rotation_arc(along.normalize(), (along + more * away).normalize());
            let parent = rig.parent(arm).map_or(Quat::IDENTITY, |it| posed.bone(it).turn);
            out.push((arm, parent.conjugate() * turn * shoulder.turn));
        }
    }
    out
}

/// Somebody who moves.
pub struct Body {
    pub person: Person,
    next_up: Option<Box<Next>>,
    body: Muscles,
    face: Option<Muscles>,
    /// Her head and both lips in the face, and where those lips are against that head at rest.
    lips: Option<([u16; 3], [Vec3; 2])>,
    /// Her face already has the moment of this picture.
    faced: bool,
    pieces: Vec<Piece>,
    /// Where each wrinkle of the face goes in the frame.
    folds: Vec<Option<usize>>,
    /// In the order of the hairstyles.
    strands: Vec<Strands>,
    /// The next numbers for something new to wear and for new hair.
    next: [u64; 2],
    /// The start of the numbers of her things.
    id: u64,
}

impl Body {
    /// `motion` names the bones that come in with every moment, and `controls` the numbers of the face.
    pub fn new(person: Person, id: u64, motion: &[String], controls: &[String]) -> Result<Self> {
        let body = Muscles::new(person.body.clone().context("somebody without a body")?, motion, &[])?;
        let face = person.face.clone().map(|rig| Muscles::new(rig, motion, controls)).transpose()?;
        let mut out = Self {
            folds: face.iter().flat_map(|face| face.rig.masks()).map(|name| wrinkles::slot(name)).collect(),
            body,
            lips: face.as_ref().and_then(|face| {
                let bones = face.rig.skeleton();
                let [head, upper, lower] = ["head", "FACIAL_C_LipUpper", "FACIAL_C_LipLower"].map(|name| bones.find(name));
                let lips = [head?, upper?, lower?];
                Some((lips, against_head(&bones.rest().placed(bones), lips)))
            }),
            faced: false,
            face,
            pieces: Vec::new(),
            strands: Vec::new(),
            next: [0; 2],
            next_up: None,
            id,
            person,
        };
        out.dress(Vec::new(), Vec::new())?;
        Ok(out)
    }

    /// Put on what [`crate::Change`] gave. She stays where she is, and what she kept on swings on. A few pictures later all of
    /// it shows at once.
    pub fn wear(&mut self, person: Person) -> Result<()> {
        let had: Vec<_> = self.person.worn.iter().map(tag).collect();
        let was = std::mem::replace(&mut self.person, person);
        let (pieces, strands) = (std::mem::take(&mut self.pieces), std::mem::take(&mut self.strands));
        // The new things are made as if she wore nothing yet, and she gets back what she has on.
        let made = self.dress(Vec::new(), Vec::new());
        let fresh = (std::mem::replace(&mut self.pieces, pieces), std::mem::replace(&mut self.strands, strands));
        let person = std::mem::replace(&mut self.person, was);
        made?;
        let named = |it: Piece| (tag(&person.worn[it.worn]), it);
        let pieces: Vec<_> = fresh.0.into_iter().map(named).filter(|(name, _)| !had.contains(name)).collect();
        let strands: Vec<_> = fresh
            .1
            .into_iter()
            .zip(&person.hair)
            .map(|(it, hair)| (hair.key.clone(), it))
            .filter(|(key, _)| !self.person.hair.iter().any(|it| it.key == *key))
            .collect();
        let ready = pieces.is_empty() && strands.is_empty();
        self.next_up = Some(Box::new(Next { person, pieces, strands, awake: 0, rests: None, ready }));
        Ok(())
    }

    /// How far her soles are above the ground in the next picture. Ask it before every pose that [`Body::stand`] gets, so that
    /// new shoes and the height that goes with them come together.
    pub fn lift(&self) -> f32 {
        self.next_up.as_ref().filter(|it| it.ready).map_or(&self.person, |it| &it.person).lift()
    }

    /// From her bare soles down to what she really has on the ground, also when that is a hard shell. See [`Person::sole`].
    pub fn sole(&self) -> f32 {
        self.next_up.as_ref().filter(|it| it.ready).map_or(&self.person, |it| &it.person).sole()
    }

    /// Whether something is still on its way from [`Body::wear`] to a picture.
    pub fn changes(&self) -> bool {
        self.next_up.is_some()
    }

    /// One picture nearer to her new clothes.
    fn come(&mut self, frame: &mut Frame) -> Result<()> {
        let Some(mut next) = self.next_up.take() else { return Ok(()) };
        let find = |source: Option<Source>| match source {
            Some(Source { face: false, bone }) => self.body.posed.bones()[usize::from(bone)].matrix(),
            Some(Source { face: true, bone }) => self.face.as_ref().map_or(Affine3A::IDENTITY, |face| face.posed.bones()[usize::from(bone)].matrix()),
            None => self.body.posed.bones()[0].matrix(),
        };
        let pose = |from: &[(Option<Source>, Affine3A)]| from.iter().map(|(source, back)| find(*source) * *back).collect::<Vec<_>>();
        if !next.ready {
            if let Some(rests) = &next.rests {
                match rests.try_recv() {
                    Ok((pieces, strands)) => (next.pieces, next.strands, next.rests, next.ready) = (pieces, strands, None, true),
                    Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => bail!("the new clothes of {} never came to rest", self.person.name),
                }
                if next.ready {
                    // She went on meanwhile. From here it goes with her, and the next picture shows it.
                    next.pieces.iter_mut().filter_map(|(_, it)| it.swings.as_mut()).for_each(|it| it.cloth.carry(&pose(&it.from), &Air::default()));
                    next.strands.iter_mut().filter_map(|(_, it)| it.loose.as_mut()).for_each(|it| it.hair.carry(&pose(&it.from)));
                }
            } else {
                if let Some((_, piece)) = next.pieces.get(next.awake) {
                    // The card makes room for one of them, and nobody sees it yet.
                    let item = &next.person.worn[piece.worn];
                    if item.hangs.is_none() {
                        let first = frame.bones.len() as u32;
                        frame.bones.extend(piece.from.iter().zip(&item.back).map(|(source, back)| find(*source) * *back));
                        frame.things.push(Thing {
                            id: self.id + piece.number,
                            shape: item.shape,
                            place: Affine3A::IDENTITY,
                            materials: item.materials.clone(),
                            bend: Some(Bend { first, cage: None, wrinkles: None }),
                            seen: false,
                            shadow: false,
                            person: true,
                        });
                    }
                    next.awake += 1;
                }
                if next.awake == next.pieces.len() {
                    self.settle(&mut next, pose)?;
                }
            }
            self.next_up = Some(next);
            return Ok(());
        }
        // Everything is ready. What she keeps on goes on as it was.
        let up = Vec3::Z * (next.person.lift() - self.person.lift());
        let was = std::mem::replace(&mut self.person, next.person);
        let kept = std::mem::take(&mut self.pieces).into_iter().map(|it| {
            let worn = &was.worn[it.worn];
            (tag(worn), it)
        });
        let hair = std::mem::take(&mut self.strands).into_iter().zip(was.hair).map(|(it, hair)| (hair.key, it));
        let (pieces, strands) = (kept.chain(next.pieces).collect(), hair.chain(next.strands).collect());
        self.dress(pieces, strands)?;
        // On other shoes she stands higher or lower at once, and nothing on her may take that for a jump.
        for piece in &mut self.pieces {
            piece.swings.iter_mut().for_each(|it| it.cloth.shift(up));
            piece.drop.iter_mut().for_each(|it| it.0.shift(up));
        }
        self.strands.iter_mut().filter_map(|it| it.loose.as_mut()).for_each(|it| it.hair.shift(up));
        Ok(())
    }

    /// Let new cloth and hair come to rest in the pose of this moment, on a thread.
    fn settle(&self, next: &mut Next, pose: impl Fn(&[(Option<Source>, Affine3A)]) -> Vec<Affine3A>) -> Result<()> {
        let (mut pieces, mut strands) = (std::mem::take(&mut next.pieces), std::mem::take(&mut next.strands));
        for (_, piece) in &mut pieces {
            if let Some(swings) = &mut piece.swings {
                swings.joints = pose(&swings.from);
            }
        }
        for (_, it) in &mut strands {
            if let Some(loose) = &mut it.loose {
                loose.joints = pose(&loose.from);
            }
        }
        let (done, rests) = channel();
        std::thread::Builder::new().name("clothes".into()).spawn(move || {
            for (_, piece) in &mut pieces {
                if let Some(swings) = &mut piece.swings {
                    swings.cloth.settle(&swings.joints, &Air::default(), PUT_ON);
                }
            }
            for (_, it) in &mut strands {
                if let Some(loose) = &mut it.loose {
                    loose.hair.settle(&loose.joints, &Air::default(), PUT_ON);
                }
            }
            let _ = done.send((pieces, strands));
        })?;
        next.rests = Some(rests);
        Ok(())
    }

    /// `pieces` and `strands` are what she had on, by what tells them apart.
    fn dress(&mut self, mut pieces: Vec<(Tag, Piece)>, mut strands: Vec<(String, Strands)>) -> Result<()> {
        let (body, face, person) = (&self.body, &self.face, &self.person);
        let find = |name: &str| {
            let of = |muscles: &Muscles, face| muscles.rig.skeleton().find(name).map(|bone| Source { face, bone });
            of(body, false).or_else(|| face.as_ref().and_then(|it| of(it, true)))
        };
        let [mut piece, mut strand] = self.next;
        let take = |next: &mut u64| {
            *next += 1;
            *next - 1
        };
        self.pieces = person
            .worn
            .iter()
            .enumerate()
            .map(|(index, worn)| {
                let old = pieces.iter().position(|(it, _)| *it == tag(worn)).map(|at| pieces.swap_remove(at).1);
                let from = match &worn.hangs {
                    Some((bone, _)) => vec![find(bone)],
                    None => worn.bones.iter().map(|name| find(name)).collect(),
                };
                let (number, fresh, was, hung) = old.map_or_else(|| (take(&mut piece), true, None, None), |it| (it.number, it.fresh, it.swings, it.drop));
                let swings = was.or_else(|| {
                    worn.cloth.clone().map(|pack| {
                        let cloth = Cloth::new(pack);
                        // The cage was made on the same bones as the drawn cloth.
                        let from = cloth
                            .bones()
                            .iter()
                            .map(|name| (find(name), worn.bones.iter().position(|it| it == name).map_or(Affine3A::IDENTITY, |at| worn.back[at])))
                            .collect();
                        Swinging { cloth, from, joints: Vec::new() }
                    })
                });
                let drop = hung.or_else(|| worn.drop.map(|(hook, long)| (Swing::new(&[long], CALM), hook)));
                Piece { worn: index, number, fresh, swings, drop, from, when: worn.when.clone() }
            })
            .collect();
        self.strands = person
            .hair
            .iter()
            .map(|grown| {
                if let Some(at) = strands.iter().position(|(key, _)| *key == grown.key) {
                    return Ok(strands.swap_remove(at).1);
                }
                let loose = grown.swings.as_ref().and_then(|(guides, feel)| {
                    let hair = heaven_anim::hair::Hair::new(guides, *feel)?;
                    let from =
                        hair.bones().iter().map(|name| (find(name), person.rest.get(name).map_or(Affine3A::IDENTITY, |place| place.inverse()))).collect();
                    Some(Loose { hair, from, joints: Vec::new() })
                });
                Ok(Strands { number: take(&mut strand), fresh: true, root: find(&grown.bone), loose })
            })
            .collect::<Result<_>>()?;
        self.next = [piece, strand];
        Ok(())
    }

    /// What every joint of her body did to the skin that hangs on it, from the rest pose to how she stood last.
    pub fn joints(&self) -> impl Iterator<Item = (&str, Affine3A)> {
        let bones = self.body.rig.skeleton();
        let rest = bones.rest().placed(bones);
        bones
            .names()
            .iter()
            .zip(self.body.posed.bones())
            .zip(rest.bones().to_vec())
            .map(|((name, now), rest)| (name.as_str(), now.matrix() * rest.matrix().inverse()))
    }

    /// Cloth that swings, by its file, with what the solver did to each point of its cage last.
    pub fn swinging(&self) -> impl Iterator<Item = (&str, &Cloth)> {
        self.pieces.iter().filter_map(|piece| Some((self.person.worn[piece.worn].asset.as_str(), &piece.swings.as_ref()?.cloth)))
    }

    /// Where an arm hangs beside a thick coat, let it hang a little further out at the
    /// shoulder. Between a thigh and a hand pressed against it no cloth would fit.
    ///
    /// `busy` says how far each hand is at something that it holds, touches or reaches for. Such an arm stays as it was solved: the pen is
    /// where the plan has it, and the hand has to be there too.
    fn room_for_coat(&mut self, busy: [f32; 2]) {
        let Some(swing) = self.pieces.iter().filter_map(|it| it.swings.as_ref()).find(|it| it.cloth.pack().coat_front.is_some()) else { return };
        let pack = swing.cloth.pack();
        let rig = self.body.rig.skeleton();
        let (Some(hips), Some(waist)) = (rig.find("pelvis"), pack.limbs.first()) else { return };
        let posed = &self.body.posed;
        let across = (posed.bone(hips).matrix() * swing.from[waist.joint as usize].1).transform_vector3(Vec3::X).normalize_or_zero();
        let width = pack.points.iter().filter(|p| (p[2] - waist.from[2]).abs() < 0.19).map(|p| p[0].abs()).fold(0.0, f32::max);
        let turns = aside(rig, posed, across, width, busy);
        if !turns.is_empty() {
            let was: Vec<_> = turns.iter().map(|(arm, turn)| (*arm, std::mem::replace(&mut self.body.pose.bone(*arm).turn, *turn))).collect();
            self.body.pose.place(rig, &mut self.body.posed);
            for (arm, turn) in was {
                self.body.pose.bone(arm).turn = turn;
            }
        }
    }

    /// Between her eyes, as she stood last. None for somebody without a face.
    pub fn eyes(&self) -> Option<Vec3> {
        let face = self.face.as_ref()?;
        let eye = |name| face.rig.skeleton().find(name).map(|bone| face.posed.bones()[usize::from(bone)].at);
        Some((eye("FACIAL_L_Eye")? + eye("FACIAL_R_Eye")?) / 2.0)
    }

    /// Between her lips, and which way her face looks. None for somebody without a face.
    pub fn mouth(&self) -> Option<(Vec3, Vec3)> {
        let face = self.face.as_ref()?;
        let joint = |name| face.rig.skeleton().find(name).map(|bone| face.posed.bone(bone).at);
        let (left, right) = (joint("FACIAL_L_Eye")?, joint("FACIAL_R_Eye")?);
        let eyes = (left + right) * 0.5;
        if let (Some(upper), Some(lower)) = (joint("FACIAL_C_LipUpper"), joint("FACIAL_C_LipLower")) {
            let lips = (upper + lower) * 0.5;
            let mut ahead = (eyes - lips).cross(right - left).try_normalize()?;
            if joint("FACIAL_C_NoseTip").is_some_and(|nose| (nose - eyes).dot(ahead) < 0.0) {
                ahead = -ahead;
            }
            return Some((lips, ahead));
        }
        let ahead = Vec3::Z.cross(right - left).normalize_or(Vec3::Y);
        Some((eyes - Vec3::Z * 0.072 + ahead * 0.03, ahead))
    }

    /// The numbers of the face come in for these controls from now on.
    pub(crate) fn follows(&mut self, controls: &[String]) {
        if let Some(face) = &mut self.face {
            face.controls = face.rig.bind(controls.iter().map(String::as_str));
        }
    }

    /// Her lips in this moment, with the words that she speaks. `rest` is how they are when her face does nothing.
    pub(crate) fn lips(&mut self, moment: &plan::Person) -> Option<Mouth> {
        let (face, (bones, rest)) = (self.face.as_mut()?, self.lips?);
        face.solve(&moment.body, &moment.face);
        self.faced = true;
        Some(Mouth { head: *face.posed.bone(bones[0]), rest, now: against_head(&face.posed, bones) })
    }

    /// A new picture begins, and nobody worked out her face for it yet.
    pub(crate) fn begins(&mut self) {
        self.faced = false;
    }

    pub(crate) fn shows_head(&self, moment: &plan::Person, lens: Option<Vec3>) -> bool {
        moment.head || lens.zip(self.eyes()).is_some_and(|(lens, eyes)| lens.distance(eyes) > AWAY)
    }

    /// Put her in the picture. `worn` says how her switches stand, and one that is not named stands as she comes in.
    /// `passed` is the time since the last picture, or none after a cut.
    /// `lens` is where the staged camera is, if there is one.
    pub fn stand(&mut self, moment: &plan::Person, worn: &HashMap<&str, &str>, lens: Option<Vec3>, passed: Option<f32>, frame: &mut Frame) {
        let air = Air { wind: frame.wind, ..Air::default() };
        self.body.solve(&moment.body, &[]);
        self.room_for_coat(moment.busy);
        // Whoever has something between her lips has the face of this moment already.
        if let Some(face) = self.face.as_mut().filter(|_| !std::mem::take(&mut self.faced)) {
            face.solve(&moment.body, &moment.face);
        }
        // Whoever we look through has no head only as long as the camera is in it, whatever the staging says.
        let head = self.shows_head(moment, lens);
        if let Err(why) = self.come(frame) {
            heaven_asset::trail::lost(format!("{} keeps on what she wears: {why:#}", self.person.name));
        }
        let find = |source: Option<Source>| match source {
            Some(Source { face: false, bone }) => self.body.posed.bones()[usize::from(bone)].matrix(),
            Some(Source { face: true, bone }) => self.face.as_ref().map_or(Affine3A::IDENTITY, |face| face.posed.bones()[usize::from(bone)].matrix()),
            None => self.body.posed.bones()[0].matrix(),
        };
        // A wrinkle can stand in two maps, and then it has two places.
        let first_fold = frame.wrinkles.len() as u32;
        if let Some(face) = &self.face {
            frame.wrinkles.resize(first_fold as usize + WRINKLES, 0.0);
            for (slot, amount) in self.folds.iter().zip(face.work.masks()) {
                if let Some(slot) = slot {
                    frame.wrinkles[first_fold as usize + slot] = *amount;
                }
            }
        }
        for piece in &mut self.pieces {
            let item = &self.person.worn[piece.worn];
            let on = if piece.when.is_empty() {
                item.visible
            } else {
                piece
                    .when
                    .iter()
                    .all(|(switch, state)| worn.get(switch.as_str()).copied().or_else(|| self.person.switches.get(switch).map(String::as_str)) == Some(state))
            };
            if !on {
                continue;
            }
            let joins = std::mem::take(&mut piece.fresh);
            let (place, bend) = match &item.hangs {
                Some((_, place)) => {
                    let still = find(piece.from[0]) * *place;
                    let hung = piece.drop.as_mut().map(|(swing, hook)| {
                        let (scale, turn, _) = still.to_scale_rotation_translation();
                        let at = still.transform_point3(*hook);
                        match passed {
                            Some(seconds) if !joins => swing.step(at, turn, &air, seconds),
                            _ => swing.settle(at, turn, &air),
                        }
                        let (at, turn) = swing.places().next().unwrap_or((at, turn));
                        Affine3A::from_scale_rotation_translation(scale, turn, at) * Affine3A::from_translation(-*hook)
                    });
                    (hung.unwrap_or(still), None)
                }
                None => {
                    let first = frame.bones.len() as u32;
                    frame.bones.extend(piece.from.iter().zip(&item.back).map(|(source, back)| find(*source) * *back));
                    let cage = piece.swings.as_mut().map(|swings| {
                        swings.joints.clear();
                        swings.joints.extend(swings.from.iter().map(|(source, back)| find(*source) * *back));
                        match passed {
                            Some(seconds) if joins => swings.cloth.join(&swings.joints, &air, seconds),
                            Some(seconds) => swings.cloth.step(&swings.joints, &air, seconds),
                            None => swings.cloth.settle(&swings.joints, &air, SETTLE),
                        }
                        // Cloth that got caught somewhere hangs still for a picture, instead of taking the whole picture along.
                        let shifts = bytemuck::cast_slice::<_, [[f32; 4]; 3]>(swings.cloth.shifts());
                        if shifts.iter().any(|[from, to, _]| !(Vec3::from_slice(from).distance(Vec3::from_slice(to)) < CAUGHT)) {
                            swings.cloth.settle(&swings.joints, &air, SETTLE);
                        }
                        let first = frame.shifts.len() as u32;
                        frame.shifts.extend(bytemuck::cast_slice::<_, [[f32; 4]; 3]>(swings.cloth.shifts()));
                        first
                    });
                    (Affine3A::IDENTITY, Some(Bend { first, cage, wrinkles: (item.name == "Face" && self.face.is_some()).then_some(first_fold) }))
                }
            };
            // Nobody sees the inside of the head he looks through, but it still throws a shadow.
            let seen = head || !item.head;
            frame.things.push(Thing {
                id: self.id + piece.number,
                shape: item.shape,
                place,
                materials: item.materials.clone(),
                bend,
                seen,
                shadow: true,
                person: true,
            });
        }
        if !head {
            frame.viewers.push(self.id..self.id + HAIRS);
        }
        let skin = |worn: usize| self.id + self.pieces.get(worn).map_or(0, |it| it.number);
        for (hair, strands) in self.person.hair.iter().zip(&mut self.strands).filter(|(hair, _)| hair.visible) {
            let joins = std::mem::take(&mut strands.fresh);
            let guides = strands.loose.as_mut().map_or(Vec::new(), |it| {
                it.joints.clear();
                it.joints.extend(it.from.iter().map(|(source, back)| find(*source) * *back));
                match passed {
                    Some(seconds) if joins => it.hair.join(&it.joints, &air, seconds),
                    Some(seconds) => it.hair.step(&it.joints, &air, seconds),
                    None => it.hair.settle(&it.joints, &air, SETTLE),
                }
                bytemuck::cast_slice(it.hair.points()).to_vec()
            });
            frame.hair.push(Hair {
                id: self.id + HAIRS + strands.number,
                shape: hair.shape,
                place: find(strands.root) * hair.place,
                looks: hair.looks.clone(),
                guides,
                skin: hair.skin.map(skin),
                head: self.id,
                seen: head,
                shadow: hair.shadow,
            });
        }
    }
}
