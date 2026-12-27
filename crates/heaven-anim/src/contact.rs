//! What the feet of somebody press on the ground, step by step, out of a take and the weight of the body.

use glam::{Vec2, Vec3};
use heaven_asset::{Contact, Print};

use crate::{BodyMass, Human, LEFT, RIGHT, Take, Touch, heading, mass::GRAVITY, repair};

/// What each heel and ball gives the ground, in stretches of at most a thirtieth of a second.
/// The take uses the bones of `human`. Without marked touches, look for them as in the mass solver.
pub fn footfalls(take: &Take, human: &Human, body: &BodyMass, source: u32) -> Vec<Contact> {
    loads(take, human, body, source).pads.into_iter().map(|(_, _, c)| c).collect()
}

// Keep the identity of each pad and the original balance error until the ground has answered.
#[derive(Default)]
pub(crate) struct Loads {
    pub pads: Vec<(usize, usize, Contact)>,
    pub outside: f32,
}

pub(crate) fn loads(take: &Take, human: &Human, body: &BodyMass, source: u32) -> Loads {
    if take.poses.len() < 2 {
        return Loads::default();
    }
    let mut marked;
    let take = if take.touches.is_empty() {
        marked = take.clone();
        repair::find_touches(&mut marked, human);
        &marked
    } else {
        take
    };
    let report = body.inverse_dynamics_residual(human, take, GRAVITY);
    let mut out = Vec::new();
    let mut frame = 0;
    let mut posed = human.place(&take.poses[0]);
    // Where the soles were a frame ago, for how fast one comes down.
    let mut before = [LEFT, RIGHT].map(|side| human.sole(&posed, side));
    let mut stood = Touch::NONE;
    while frame + 1 < take.poses.len() {
        let touch = take.touches.get(frame).copied().unwrap_or_default();
        let limit = (frame + (take.fps / 30.0).floor().max(1.0) as usize).min(take.poses.len() - 1);
        let mut next = frame + 1;
        // The inverse dynamics solver measures the change of momentum over a thirtieth of a
        // second. At touchdown the first pads take that blow. A ball joining a planted heel
        // partway through the interval must not cut the heel impulse down to one frame.
        let landing = frame > 0 && stood == Touch::NONE && touch != Touch::NONE;
        while next < limit {
            let now = take.touches.get(next).copied().unwrap_or_default();
            if now != touch {
                if !landing || now.0 & touch.0 != touch.0 {
                    break;
                }
                // A pad with its own downward speed starts a separate blow.
                let joins = Touch(now.0 & !take.touches[next - 1].0);
                if joins != Touch::NONE && comes_down(take, human, next, joins) {
                    break;
                }
            }
            next += 1;
        }
        let after = human.place(&take.poses[next]);
        let shoes = repair::shoes(&posed, human, 0.0);
        let mut pads = Vec::with_capacity(4);
        let mut parts = [(0, 0); 4];
        for side in [LEFT, RIGHT] {
            let sole = human.sole(&posed, side);
            let finish = human.sole(&after, side);
            let shoe = shoes[side];
            for (part, flag) in [Touch::HEEL[side], Touch::BALL[side]].into_iter().enumerate() {
                if !touch.has(flag) {
                    continue;
                }
                let at = sole[part];
                let end = shoe[part * 3];
                let wide = shoe[4 + 2 * part].distance(shoe[5 + 2 * part]) * 0.5;
                let half = Vec2::new(wide, at.distance(end));
                let yaw = heading(if part == 0 { at - end } else { end - at });
                let slip = (finish[part] - at).with_z(0.0);
                // What did not stand a moment ago came down, and on the first frame everybody already stood.
                let comes = if stood.has(flag) || frame == 0 { 0.0 } else { ((before[side][part].z - at.z) * take.fps).max(0.0) };
                parts[pads.len()] = (side, part);
                pads.push(Contact {
                    from: 0.0,
                    seconds: 0.0,
                    at,
                    normal: Vec3::Z,
                    impulse: Vec3::ZERO,
                    slip,
                    comes: Some(comes),
                    source,
                    print: Print { half, yaw, oval: true },
                });
            }
        }
        let steps = ((next - frame) as f32 * 30.0 / take.fps).ceil() as usize;
        let seconds = (next - frame) as f32 / (take.fps * steps as f32);
        let samples = if landing { 1 } else { next - frame };
        let duration = (next - frame) as f32 / (samples as f32 * take.fps);
        for f in &report.frames[frame..frame + samples] {
            if pads.is_empty() || f.ground.z <= 0.0 {
                continue;
            }
            let point = f.zmp.map_or_else(|| body.com(&posed), |zmp| zmp.at);
            let shares = distribute(&pads, point.truncate());
            for (pad, share) in pads.iter_mut().zip(shares) {
                pad.impulse -= f.ground * (share * duration);
            }
        }
        for step in 0..steps {
            for (pad, (side, part)) in pads.iter().zip(parts) {
                if pad.presses() <= 0.0 {
                    continue;
                }
                let slip = pad.slip / steps as f32;
                out.push((
                    side,
                    part,
                    Contact {
                        from: frame as f32 / take.fps + step as f32 * seconds,
                        seconds,
                        at: pad.at + step as f32 * slip,
                        slip,
                        impulse: pad.impulse / steps as f32,
                        comes: if step == 0 { pad.comes } else { Some(0.0) },
                        ..*pad
                    },
                ));
            }
        }
        // The last frame before the next stretch.
        let last = human.place(&take.poses[next - 1]);
        before = [LEFT, RIGHT].map(|side| human.sole(&last, side));
        stood = take.touches.get(next - 1).copied().unwrap_or_default();
        posed = after;
        frame = next;
    }
    let outside = report.frames.iter().filter_map(|f| f.zmp).map(|p| p.outside).fold(0.0, f32::max);
    Loads { pads: out, outside }
}

fn comes_down(take: &Take, human: &Human, frame: usize, joins: Touch) -> bool {
    let before = human.place(&take.poses[frame - 1]);
    let now = human.place(&take.poses[frame]);
    [LEFT, RIGHT].into_iter().any(|side| {
        let was = human.sole(&before, side);
        let is = human.sole(&now, side);
        (joins.has(Touch::HEEL[side]) && was[0].z > is[0].z) || (joins.has(Touch::BALL[side]) && was[1].z > is[1].z)
    })
}

// Find nonnegative loads whose centre is near the zero moment point. Starting with equal shares,
// move load between pairs along the line joining them. A pair always keeps its total force.
fn distribute(pads: &[Contact], point: Vec2) -> [f32; 4] {
    let mut shares = [1.0 / pads.len() as f32; 4];
    let mut gap = point - pads.iter().map(|p| p.at.truncate()).sum::<Vec2>() * shares[0];
    for _ in 0..4 {
        for i in 0..pads.len() {
            for j in i + 1..pads.len() {
                let line = (pads[j].at - pads[i].at).truncate();
                let shift = (gap.dot(line) / line.length_squared().max(1e-8)).clamp(-shares[j], shares[i]);
                shares[i] -= shift;
                shares[j] += shift;
                gap -= shift * line;
            }
        }
    }
    shares
}
