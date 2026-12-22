//! Scalar fields shared by the particle inspector and command editor.
use gana_core::SceneParticleEmitter;

pub const LABELS: [&str; 27] = [
    "Rate",
    "Capacity",
    "Seed",
    "Lifetime min",
    "Lifetime max",
    "Speed min",
    "Speed max",
    "Cone radians",
    "Drag",
    "Direction X",
    "Direction Y",
    "Direction Z",
    "Gravity X",
    "Gravity Y",
    "Gravity Z",
    "Size start",
    "Size end",
    "Start red",
    "Start green",
    "Start blue",
    "Start alpha",
    "End red",
    "End green",
    "End blue",
    "End alpha",
    "Inherit velocity",
    "Emission radius",
];

pub fn value(emitter: &SceneParticleEmitter, channel: usize) -> Option<String> {
    match channel {
        0 => Some(emitter.settings.rate.to_string()),
        1 => Some(emitter.settings.capacity.to_string()),
        2 => Some(emitter.seed.to_string()),
        _ => scalar(&emitter.settings, channel).map(|v| v.to_string()),
    }
}

fn scalar(s: &gana_core::ParticleSettings, channel: usize) -> Option<f32> {
    match channel {
        3..=4 => Some(s.lifetime[channel - 3]),
        5..=6 => Some(s.speed[channel - 5]),
        7 => Some(s.cone_radians),
        8 => Some(s.drag),
        9..=11 => Some(s.direction[channel - 9]),
        12..=14 => Some(s.gravity[channel - 12]),
        15..=16 => Some(s.size[channel - 15]),
        17..=20 => Some(s.color_start[channel - 17]),
        21..=24 => Some(s.color_end[channel - 21]),
        25 => Some(s.inherit_velocity),
        26 => Some(s.emission_radius),
        _ => None,
    }
}

/// Apply to a copy so a rejected edit never changes the scene.
pub fn apply(emitter: &mut SceneParticleEmitter, channel: usize, text: &str) -> Result<(), String> {
    if channel == 1 {
        emitter.settings.capacity = text.parse().map_err(|_| "Invalid particle capacity")?;
    } else if channel == 2 {
        emitter.seed = text.parse().map_err(|_| "Invalid particle seed")?;
    } else {
        let v: f32 = text.parse().map_err(|_| "Invalid particle value")?;
        let s = &mut emitter.settings;
        match channel {
            0 => s.rate = v,
            3..=4 => s.lifetime[channel - 3] = v,
            5..=6 => s.speed[channel - 5] = v,
            7 => s.cone_radians = v,
            8 => s.drag = v,
            9..=11 => s.direction[channel - 9] = v,
            12..=14 => s.gravity[channel - 12] = v,
            15..=16 => s.size[channel - 15] = v,
            17..=20 => s.color_start[channel - 17] = v,
            21..=24 => s.color_end[channel - 21] = v,
            25 => s.inherit_velocity = v,
            26 => s.emission_radius = v,
            _ => return Err("Invalid particle field".into()),
        }
    }
    emitter.settings.validate()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_particle_fields_round_trip() {
        let original = SceneParticleEmitter {
            object: 1,
            seed: u64::MAX,
            autostart: true,
            settings: Default::default(),
        };
        for channel in 0..LABELS.len() {
            let mut copy = original.clone();
            apply(&mut copy, channel, &value(&original, channel).unwrap()).unwrap();
            assert_eq!(copy, original);
        }
        assert!(value(&original, 27).is_none());
    }
}
