//! Self-contained tests for the Motion Studio grading gate (`heaven_clip::studio`).

mod common;

use std::fmt::Write as _;

use glam::Vec3;
use heaven_anim::{BodyMass, Human, Take, Touch};
use heaven_clip::studio::{Comparison, Grade, GradeThresholds, compare_takes, grade_take, import_clip};

fn standing_take(human: &Human, frames: usize, fps: f32) -> Take {
    let rest = human.skeleton.rest();
    let mut take = Take::new(human.skeleton.clone(), fps, vec![rest; frames]);
    let both = Touch::HEEL[0].with(Touch::BALL[0]).with(Touch::HEEL[1]).with(Touch::BALL[1]);
    take.touches = vec![both; frames];
    take
}

fn hovering_take(human: &Human, frames: usize, fps: f32, height_m: f32) -> Take {
    let mut pose = human.skeleton.rest();
    human.shift(&mut pose, Vec3::Z * height_m);
    Take::new(human.skeleton.clone(), fps, vec![pose; frames])
}

fn sliding_take(human: &Human, frames: usize, fps: f32, speed_mps: f32) -> Take {
    let poses = (0..frames)
        .map(|frame| {
            let mut pose = human.skeleton.rest();
            let t = frame as f32 / fps;
            human.shift(&mut pose, Vec3::NEG_Y * (speed_mps * t));
            pose
        })
        .collect();
    Take::new(human.skeleton.clone(), fps, poses)
}

fn noisy_hovering_take(human: &Human, frames: usize, fps: f32) -> Take {
    let poses = (0..frames)
        .map(|frame| {
            let mut pose = human.skeleton.rest();
            let jitter = if frame % 2 == 0 { 0.08 } else { -0.08 };
            human.shift(&mut pose, Vec3::new(jitter, 0.0, 0.45));
            pose
        })
        .collect();
    Take::new(human.skeleton.clone(), fps, poses)
}

fn synthetic_bvh(frames: usize, fps: f32) -> String {
    let header = "\
HIERARCHY
ROOT Hips
{
  OFFSET 0.0 95.0 0.0
  CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation
  JOINT Spine
  {
    OFFSET 0.0 20.0 0.0
    CHANNELS 3 Zrotation Xrotation Yrotation
    JOINT Chest
    {
      OFFSET 0.0 30.0 0.0
      CHANNELS 3 Zrotation Xrotation Yrotation
      JOINT Neck
      {
        OFFSET 0.0 10.0 0.0
        CHANNELS 3 Zrotation Xrotation Yrotation
        JOINT Head
        {
          OFFSET 0.0 12.0 0.0
          CHANNELS 3 Zrotation Xrotation Yrotation
          End Site
          {
            OFFSET 0.0 15.0 0.0
          }
        }
      }
      JOINT LeftShoulder
      {
        OFFSET 5.0 3.0 0.0
        CHANNELS 3 Zrotation Xrotation Yrotation
        JOINT LeftArm
        {
          OFFSET 12.0 0.0 0.0
          CHANNELS 3 Zrotation Xrotation Yrotation
          JOINT LeftForeArm
          {
            OFFSET 0.0 -27.0 0.0
            CHANNELS 3 Zrotation Xrotation Yrotation
            JOINT LeftHand
            {
              OFFSET 0.0 -25.0 0.0
              CHANNELS 3 Zrotation Xrotation Yrotation
              End Site
              {
                OFFSET 0.0 -10.0 0.0
              }
            }
          }
        }
      }
      JOINT RightShoulder
      {
        OFFSET -5.0 3.0 0.0
        CHANNELS 3 Zrotation Xrotation Yrotation
        JOINT RightArm
        {
          OFFSET -12.0 0.0 0.0
          CHANNELS 3 Zrotation Xrotation Yrotation
          JOINT RightForeArm
          {
            OFFSET 0.0 -27.0 0.0
            CHANNELS 3 Zrotation Xrotation Yrotation
            JOINT RightHand
            {
              OFFSET 0.0 -25.0 0.0
              CHANNELS 3 Zrotation Xrotation Yrotation
              End Site
              {
                OFFSET 0.0 -10.0 0.0
              }
            }
          }
        }
      }
    }
  }
  JOINT LeftUpLeg
  {
    OFFSET 9.0 -5.0 0.0
    CHANNELS 3 Zrotation Xrotation Yrotation
    JOINT LeftLeg
    {
      OFFSET 0.0 -42.0 0.0
      CHANNELS 3 Zrotation Xrotation Yrotation
      JOINT LeftFoot
      {
        OFFSET 0.0 -41.0 0.0
        CHANNELS 3 Zrotation Xrotation Yrotation
        JOINT LeftToeBase
        {
          OFFSET 0.0 -7.0 13.0
          CHANNELS 3 Zrotation Xrotation Yrotation
          End Site
          {
            OFFSET 0.0 0.0 6.0
          }
        }
      }
    }
  }
  JOINT RightUpLeg
  {
    OFFSET -9.0 -5.0 0.0
    CHANNELS 3 Zrotation Xrotation Yrotation
    JOINT RightLeg
    {
      OFFSET 0.0 -42.0 0.0
      CHANNELS 3 Zrotation Xrotation Yrotation
      JOINT RightFoot
      {
        OFFSET 0.0 -41.0 0.0
        CHANNELS 3 Zrotation Xrotation Yrotation
        JOINT RightToeBase
        {
          OFFSET 0.0 -7.0 13.0
          CHANNELS 3 Zrotation Xrotation Yrotation
          End Site
          {
            OFFSET 0.0 0.0 6.0
          }
        }
      }
    }
  }
}
MOTION
";
    // 1 root (6 channels) + 20 child joints (3 channels each) = 66 channels total.
    let mut out = String::from(header);
    let _ = writeln!(out, "Frames: {frames}");
    let _ = writeln!(out, "Frame Time: {:.7}", 1.0 / fps);
    let mut rest_rotations = String::new();
    for _ in 0..63 {
        rest_rotations.push_str(" 0");
    }
    for _ in 0..frames {
        let _ = writeln!(out, "0 95 0{rest_rotations}");
    }
    out
}

#[test]
fn grade_take_passes_standing_and_rejects_hovering_and_sliding() {
    let human = common::human();
    let body = BodyMass::standard(&human);
    let thresholds = GradeThresholds::default();

    let clean = standing_take(&human, 60, 30.0);
    let clean_grade = grade_take(&clean, &human, &body, &thresholds);
    assert!(clean_grade.passed, "expected clean standing clip to pass: {clean_grade}");
    assert!(clean_grade.reasons.is_empty());
    assert!(clean_grade.report.ghost_force_worst_n < 1.0);
    assert!(clean_grade.report.slide_worst_mm < 1.0);
    assert!(clean_grade.report.zmp_out_mm < 1.0);

    let json = serde_json::to_string(&clean_grade).unwrap();
    let decoded: Grade = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, clean_grade);

    let hovering = hovering_take(&human, 60, 30.0, 0.50);
    let hover_grade = grade_take(&hovering, &human, &body, &thresholds);
    assert!(!hover_grade.passed, "expected hovering clip to fail");
    assert!(hover_grade.report.ghost_force_worst_n > 400.0, "hovering should demand roughly body weight: {:?}", hover_grade.report);
    assert!(hover_grade.reasons.iter().any(|r| r.contains("ghost force")), "reasons should name ghost force: {:?}", hover_grade.reasons);

    let sliding = sliding_take(&human, 45, 30.0, 0.20);
    let slide_grade = grade_take(&sliding, &human, &body, &thresholds);
    assert!(!slide_grade.passed, "expected sliding clip to fail");
    assert!(slide_grade.report.slide_worst_mm > thresholds.max_slide_mm, "expected slide > threshold: {:?}", slide_grade.report);
    assert!(slide_grade.reasons.iter().any(|r| r.contains("foot slide")), "reasons should name foot slide: {:?}", slide_grade.reasons);
}

#[test]
fn compare_takes_captures_improvement_from_raw_to_tracked() {
    let human = common::human();
    let body = BodyMass::standard(&human);
    let thresholds = GradeThresholds::default();

    let raw = noisy_hovering_take(&human, 60, 30.0);
    let tracked = standing_take(&human, 60, 30.0);
    let comparison = compare_takes(&raw, &tracked, &human, &body, &thresholds);

    assert!(!comparison.raw.passed, "noisy hovering raw clip must fail");
    assert!(comparison.tracked.passed, "clean tracked clip must pass: {}", comparison.tracked);
    assert!(comparison.delta_ghost_force_n < -400.0, "expected large ghost-force reduction, got {}", comparison.delta_ghost_force_n);
    assert!(comparison.delta_jolt_cm < -10.0, "expected large jolt reduction, got {}", comparison.delta_jolt_cm);

    let rendered = comparison.to_string();
    assert!(rendered.contains("raw: FAIL -> tracked: PASS"), "unexpected summary:\n{rendered}");
    assert!(rendered.contains("Ghost force"), "missing ghost force row:\n{rendered}");
    assert!(rendered.contains("ZMP outside"), "missing ZMP row:\n{rendered}");

    let json = serde_json::to_string(&comparison).unwrap();
    let decoded: Comparison = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, comparison);
}

#[test]
fn import_clip_roundtrips_synthetic_bvh_through_retarget_and_grade() {
    let world = common::World::new();
    let human = common::human();
    let body = BodyMass::standard(&human);
    let thresholds = GradeThresholds::default();

    let bvh_path = world.write("clips/stand.bvh", synthetic_bvh(45, 30.0).as_bytes());
    let imported = import_clip(&bvh_path, &human, true).expect("synthetic BVH should import and retarget cleanly");
    assert_eq!(imported.poses.len(), 45);
    assert_eq!(imported.skeleton.names(), human.skeleton.names());
    assert_eq!(imported.touches.len(), 45);

    let grade = grade_take(&imported, &human, &body, &thresholds);
    assert!(grade.passed, "expected imported standing BVH to pass grading gate:\n{grade}");
    assert!(grade.report.ghost_force_worst_n < 10.0, "unexpected ghost force: {:?}", grade.report);
    assert!(grade.report.zmp_out_mm < 5.0, "unexpected ZMP outside distance: {:?}", grade.report);
}
