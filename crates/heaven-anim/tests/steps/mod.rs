//! Whoever walks over soft ground, for the tests of beds and of feet that sink into them.

use glam::{Quat, Vec3};
use heaven_anim::{Human, Stroll, mannequin};
use heaven_asset::Grounds;

/// The same person on two skeletons whose bones have other axes.
pub fn people() -> [Human; 2] {
    [mannequin::human(), mannequin::human_turned(|i| Quat::from_scaled_axis(Vec3::new(0.3, i as f32 * 0.17, 0.5)))]
}

pub fn grounds() -> Grounds {
    Grounds::read(include_str!("../../../../assets/grounds.json")).unwrap()
}

pub fn stroll() -> Stroll {
    let foot = vec![
        [0.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 5.0],
        [0.0, 0.0, 0.0, 10.0],
        [0.0, 0.28, 0.09, 12.0],
        [0.0, 0.60, 0.07, 6.0],
        [0.0, 0.93, 0.03, 0.0],
    ];
    Stroll {
        stride: 0.72,
        seconds: 1.0,
        hips: vec![Vec3::new(0.0, -0.18, -0.035)],
        pelvis: vec![Vec3::ZERO],
        chest: vec![Vec3::ZERO],
        head: vec![0.0],
        upper: [vec![Vec3::NEG_Z], vec![Vec3::NEG_Z]],
        lower: [vec![Vec3::NEG_Z], vec![Vec3::NEG_Z]],
        foot: [foot.clone(), foot],
        leaves: [0.50; 2],
        width: [0.1; 2],
        toe_out: [6.0; 2],
    }
}

/// Longer steps, whose capture keeps marking the ball after the sole has already left the ground.
pub fn late() -> Stroll {
    let mut late = stroll();
    late.stride = 0.9;
    late.hips[0] = Vec3::new(0.0, -0.22, -0.07);
    late.leaves = [0.54; 2];
    for foot in &mut late.foot {
        foot[4] = [0.0, 0.1, 0.04, 10.0];
    }
    late
}
