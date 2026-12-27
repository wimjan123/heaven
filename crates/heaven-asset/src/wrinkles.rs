//! Which index of [`WRINKLES`] belongs to which MetaHuman facial wrinkle mask.
//!
//! A face has three wrinkle maps. Mask textures assign four movements per map
//! page in the order `shaders/looks/skin.slang` samples them.

/// 11 pages of 4 wrinkle weights, matching `shaders/looks/skin.slang`.
pub const WRINKLES: usize = 44;

/// Map page and the four movements in each mask texture. Lips appear in both
/// map 1 and map 3.
const PAGES: [(&str, [&str; 4]); WRINKLES / 4] = [
    ("wm1", ["wm1_blink_L", "wm1_blink_R", "wm1_browsRaiseInner_L", "wm1_browsRaiseInner_R"]),
    ("wm1", ["wm1_browsRaiseOuter_L", "wm1_browsRaiseOuter_R", "wm1_chinRaise_L", "wm1_chinRaise_R"]),
    ("wm1", ["wm1_jawOpen", "wm1_purse_DL", "wm1_purse_DR", "wm1_purse_UL"]),
    ("wm1", ["wm1_purse_UR", "wm1_squintInner_L", "wm1_squintInner_R", ""]),
    ("wm1", ["wm13_lips_DL", "wm13_lips_DR", "wm13_lips_UL", "wm13_lips_UR"]),
    ("wm2", ["wm2_browsDown_L", "wm2_browsDown_R", "wm2_browsLateral_L", "wm2_browsLateral_R"]),
    ("wm2", ["wm2_mouthStretch_L", "wm2_mouthStretch_R", "wm2_neckStretch_L", "wm2_neckStretch_R"]),
    ("wm2", ["wm2_noseWrinkler_L", "wm2_noseWrinkler_R", "", ""]),
    ("wm3", ["wm3_cheekRaiseInner_L", "wm3_cheekRaiseInner_R", "wm3_cheekRaiseOuter_L", "wm3_cheekRaiseOuter_R"]),
    ("wm3", ["wm3_cheekRaiseUpper_L", "wm3_cheekRaiseUpper_R", "wm3_smile_L", "wm3_smile_R"]),
    ("wm3", ["wm13_lips_DL", "wm13_lips_DR", "wm13_lips_UL", "wm13_lips_UR"]),
];

/// Map a MetaHuman animated-map mask name (such as `head_wm1_normal_head_wm1_browsRaiseInner_L`)
/// to its slot in the 44-entry wrinkle buffer.
pub fn slot(mask: &str) -> Option<usize> {
    let (map, movement) = mask.strip_prefix("head_")?.split_once("_normal_head_")?;
    PAGES
        .iter()
        .enumerate()
        .find_map(|(page, (own, four))| (*own == map).then(|| four.iter().position(|it| *it == movement)).flatten().map(|index| page * 4 + index))
}

/// Every wrinkle slot whose movement name begins with `name` (for example `browsDown` returns both sides).
pub fn like(name: &str) -> Vec<usize> {
    let all = PAGES.iter().flat_map(|(_, four)| four).enumerate();
    all.filter(|(_, it)| !it.is_empty() && it.split_once('_').is_some_and(|(_, it)| it.starts_with(name))).map(|(index, _)| index).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mask_finds_its_place() {
        assert_eq!(slot("head_wm1_normal_head_wm1_blink_L"), Some(0));
        assert_eq!(slot("head_wm2_normal_head_wm2_browsDown_L"), Some(20));
        assert_eq!(slot("head_wm2_normal_head_wm2_browsDown_R"), Some(21));
        assert_eq!((slot("head_wm1_normal_head_wm13_lips_UR"), slot("head_wm3_normal_head_wm13_lips_UR")), (Some(19), Some(43)), "lips are in two maps");
        assert_eq!(slot("head_wm9_normal_head_wm9_nothing"), None);
        assert_eq!(like("browsDown"), [20, 21]);
    }
}
