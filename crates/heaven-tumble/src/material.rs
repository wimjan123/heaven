//! Common physical materials for rigid props: friction, bounce, damping and density.

/// A physical material family shared across games.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Material {
    Wood,
    Metal,
    Plastic,
    Glass,
    Fabric,
    Paper,
    Rubber,
    Ceramic,
    Snow,
    Organic,
}

impl Material {
    pub const ALL: &'static [Self] =
        &[Self::Wood, Self::Metal, Self::Plastic, Self::Glass, Self::Fabric, Self::Paper, Self::Rubber, Self::Ceramic, Self::Snow, Self::Organic];

    /// Parses a case-insensitive material name.
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "wood" => Some(Self::Wood),
            "metal" => Some(Self::Metal),
            "plastic" => Some(Self::Plastic),
            "glass" => Some(Self::Glass),
            "fabric" => Some(Self::Fabric),
            "paper" => Some(Self::Paper),
            "rubber" => Some(Self::Rubber),
            "ceramic" => Some(Self::Ceramic),
            "snow" => Some(Self::Snow),
            "organic" => Some(Self::Organic),
            _ => None,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Wood => "wood",
            Self::Metal => "metal",
            Self::Plastic => "plastic",
            Self::Glass => "glass",
            Self::Fabric => "fabric",
            Self::Paper => "paper",
            Self::Rubber => "rubber",
            Self::Ceramic => "ceramic",
            Self::Snow => "snow",
            Self::Organic => "organic",
        }
    }

    /// `[grip, bounce, settles]` for rigid-body contacts.
    pub const fn feel(self) -> [f32; 3] {
        match self {
            Self::Wood => [0.55, 0.12, 1.2],
            Self::Metal => [0.35, 0.18, 0.8],
            Self::Plastic => [0.45, 0.15, 1.0],
            Self::Glass => [0.30, 0.22, 0.7],
            Self::Fabric => [0.80, 0.02, 2.5],
            Self::Paper => [0.65, 0.02, 3.0],
            Self::Rubber => [0.85, 0.35, 1.4],
            Self::Ceramic => [0.45, 0.18, 0.9],
            Self::Snow => [0.22, 0.02, 2.0],
            Self::Organic => [0.60, 0.08, 1.6],
        }
    }

    /// Typical bulk density in kg/m^3.
    pub const fn density(self) -> f32 {
        match self {
            Self::Wood => 650.0,
            Self::Metal => 7800.0,
            Self::Plastic => 1150.0,
            Self::Glass => 2500.0,
            Self::Fabric => 350.0,
            Self::Paper => 700.0,
            Self::Rubber => 1200.0,
            Self::Ceramic => 2300.0,
            Self::Snow => 350.0,
            Self::Organic => 950.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_material_round_trips_and_has_valid_feel() {
        for material in Material::ALL {
            assert_eq!(Material::parse(material.name()), Some(*material));
            assert_eq!(Material::parse(&material.name().to_uppercase()), Some(*material));
            let [grip, bounce, settles] = material.feel();
            assert!(grip > 0.0 && grip <= 1.0);
            assert!((0.0..=1.0).contains(&bounce));
            assert!(settles > 0.0);
            assert!(material.density() > 0.0);
        }
        assert_eq!(Material::parse("unobtainium"), None);
    }
}
