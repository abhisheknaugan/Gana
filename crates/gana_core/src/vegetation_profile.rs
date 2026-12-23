use crate::{
    scatter_vegetation, scene_io, VegetationLod, VegetationRegion, VegetationSettings,
    VegetationSpecies,
};
use std::{fmt::Write, io::Read, path::Path};

const MAX_BYTES: usize = 64 * 1024;

/// Scene mesh used for a vegetation species. The mesh retains its materials.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VegetationMeshBinding {
    pub species: u32,
    pub mesh: u64,
}

/// Versioned, reusable vegetation placement and distance-detail settings.
#[derive(Clone, Debug, PartialEq)]
pub struct VegetationProfile {
    settings: VegetationSettings,
    species: Vec<VegetationSpecies>,
    lod: VegetationLod,
}

impl VegetationProfile {
    pub fn new(
        settings: VegetationSettings,
        species: Vec<VegetationSpecies>,
        lod: VegetationLod,
    ) -> Result<Self, String> {
        scatter_vegetation(
            settings,
            VegetationRegion {
                min: [0, 0],
                max: [0, 0],
            },
            &species,
            |_, _| Ok(None),
        )?;
        Ok(Self {
            settings,
            species,
            lod,
        })
    }

    pub fn settings(&self) -> VegetationSettings {
        self.settings
    }
    pub fn species(&self) -> &[VegetationSpecies] {
        &self.species
    }
    pub fn lod(&self) -> VegetationLod {
        self.lod
    }

    pub fn encode(&self) -> Result<String, String> {
        let mut text = String::from("gana-vegetation-profile 1\n");
        let s = self.settings;
        writeln!(
            &mut text,
            "scatter {} {} {} {}",
            s.spacing, s.density, s.max_slope_degrees, s.seed
        )
        .map_err(|e| e.to_string())?;
        let (distances, density, seed) = self.lod.parameters();
        writeln!(
            &mut text,
            "lod {} {} {} {density} {seed}",
            distances[0], distances[1], distances[2]
        )
        .map_err(|e| e.to_string())?;
        for s in &self.species {
            writeln!(
                &mut text,
                "species {} {} {} {}",
                s.id, s.weight, s.scale[0], s.scale[1]
            )
            .map_err(|e| e.to_string())?;
        }
        if text.len() > MAX_BYTES {
            return Err("Vegetation profile is too large".into());
        }
        Ok(text)
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        if text.len() > MAX_BYTES {
            return Err("Vegetation profile is too large".into());
        }
        let invalid = || "Invalid vegetation profile".to_string();
        let float = |s: &str| s.parse::<f64>().map_err(|_| invalid());
        let integer = |s: &str| s.parse::<u64>().map_err(|_| invalid());
        let mut lines = text.lines();
        if lines.next() != Some("gana-vegetation-profile 1") {
            return Err("Unsupported vegetation profile".into());
        }
        let fields: Vec<_> = lines
            .next()
            .ok_or_else(invalid)?
            .split_whitespace()
            .collect();
        let ["scatter", spacing, density, slope, seed] = fields.as_slice() else {
            return Err(invalid());
        };
        let settings = VegetationSettings {
            spacing: float(spacing)?,
            density: float(density)?,
            max_slope_degrees: float(slope)?,
            seed: integer(seed)?,
        };
        let fields: Vec<_> = lines
            .next()
            .ok_or_else(invalid)?
            .split_whitespace()
            .collect();
        let ["lod", near, sparse, end, density, seed] = fields.as_slice() else {
            return Err(invalid());
        };
        let lod = VegetationLod::new(
            float(near)?,
            float(sparse)?,
            float(end)?,
            float(density)?,
            integer(seed)?,
        )?;
        let mut species = Vec::new();
        for line in lines {
            if species.len() >= 64 {
                return Err("Too many vegetation species".into());
            }
            let fields: Vec<_> = line.split_whitespace().collect();
            let ["species", id, weight, min, max] = fields.as_slice() else {
                return Err(invalid());
            };
            species.push(VegetationSpecies {
                id: id.parse().map_err(|_| invalid())?,
                weight: float(weight)?,
                scale: [float(min)?, float(max)?],
            });
        }
        Self::new(settings, species, lod)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        scene_io::save_text(path, &self.encode()?)
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut text = String::new();
        file.take(MAX_BYTES as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        Self::decode(&text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_round_trips_and_rejects_invalid_documents() {
        let profile = VegetationProfile::new(
            VegetationSettings {
                spacing: 2.,
                density: 0.7,
                max_slope_degrees: 35.,
                seed: 42,
            },
            vec![VegetationSpecies {
                id: 3,
                weight: 2.,
                scale: [0.8, 1.2],
            }],
            VegetationLod::new(10., 30., 50., 0.2, 8).unwrap(),
        )
        .unwrap();
        let text = profile.encode().unwrap();
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("gana-vegetation-profile-{nonce}.txt"));
        profile.save(&path).unwrap();
        assert_eq!(VegetationProfile::load(&path).unwrap(), profile);
        std::fs::remove_file(path).unwrap();
        assert_eq!(VegetationProfile::decode(&text).unwrap(), profile);
        assert_eq!(
            VegetationProfile::decode(&text.replace('\n', "\r\n")).unwrap(),
            profile
        );
        assert!(VegetationProfile::decode(&text.replace("profile 1", "profile 2")).is_err());
        assert!(VegetationProfile::decode(&text.replace("scatter 2", "scatter NaN")).is_err());
        assert!(VegetationProfile::decode(&(text.clone() + "species 3 1 1 2\n")).is_err());
        assert!(VegetationProfile::decode(&(text + "trailing garbage\n")).is_err());
    }
}
