//! Versioned scene particle records.
use crate::{ParticleSettings, Scene, SceneParticleEmitter, MAX_SCENE_PARTICLE_EMITTERS};
use std::fmt::Write;

pub(crate) fn encode(scene: &Scene, out: &mut String) -> Result<(), String> {
    scene.validate_particles()?;
    for emitter in &scene.particle_emitters {
        let s = &emitter.settings;
        write!(
            out,
            "particle-emitter {} {} {} {}",
            emitter.object,
            emitter.seed,
            u8::from(emitter.autostart),
            s.capacity
        )
        .map_err(|e| e.to_string())?;
        for value in [s.rate]
            .into_iter()
            .chain(s.lifetime)
            .chain(s.speed)
            .chain(s.direction)
            .chain([s.cone_radians])
            .chain(s.gravity)
            .chain([s.drag])
            .chain(s.size)
            .chain(s.color_start)
            .chain(s.color_end)
        {
            write!(out, " {value}").map_err(|e| e.to_string())?;
        }
        if s.sprite == crate::ParticleSprite::Soft {
            out.push_str(" soft");
        }
        if s.inherit_velocity != 1. {
            write!(out, " inherit:{}", s.inherit_velocity).map_err(|e| e.to_string())?;
        }
        if s.emission_radius != 0. {
            write!(out, " radius:{}", s.emission_radius).map_err(|e| e.to_string())?;
        }
        out.push('\n');
    }
    Ok(())
}

pub(crate) fn decode_line(line: &str, scene: &mut Scene, version: u32) -> Result<(), String> {
    let p: Vec<_> = line.split_whitespace().collect();
    if p.len() < 28 || p.len() > 31 {
        return Err("Invalid particle record length".into());
    }
    let mut sprite = crate::ParticleSprite::Square;
    let mut inherit_velocity = None;
    let mut emission_radius = None;
    for token in &p[28..] {
        if *token == "soft" && version >= 36 && sprite == crate::ParticleSprite::Square {
            sprite = crate::ParticleSprite::Soft;
        } else if version >= 37 && inherit_velocity.is_none() && token.starts_with("inherit:") {
            inherit_velocity = Some(
                token[8..]
                    .parse::<f32>()
                    .map_err(|_| "Invalid inherited velocity")?,
            );
        } else if version >= 38 && emission_radius.is_none() && token.starts_with("radius:") {
            emission_radius = Some(
                token[7..]
                    .parse::<f32>()
                    .map_err(|_| "Invalid emission radius")?,
            );
        } else {
            return Err("Invalid particle option".into());
        }
    }
    if p[0] != "particle-emitter" || scene.particle_emitters.len() >= MAX_SCENE_PARTICLE_EMITTERS {
        return Err("Invalid particle emitter record".into());
    }
    let object = p[1].parse().map_err(|_| "Invalid particle object")?;
    let seed = p[2].parse().map_err(|_| "Invalid particle seed")?;
    let autostart = match p[3] {
        "0" => false,
        "1" => true,
        _ => return Err("Invalid particle start flag".into()),
    };
    let capacity = p[4].parse().map_err(|_| "Invalid particle capacity")?;
    let v: Vec<f32> = p[5..28]
        .iter()
        .map(|v| v.parse().map_err(|_| "Invalid particle value".to_string()))
        .collect::<Result<_, _>>()?;
    let settings = ParticleSettings {
        sprite,
        inherit_velocity: inherit_velocity.unwrap_or(1.),
        emission_radius: emission_radius.unwrap_or(0.),
        capacity,
        rate: v[0],
        lifetime: [v[1], v[2]],
        speed: [v[3], v[4]],
        direction: [v[5], v[6], v[7]],
        cone_radians: v[8],
        gravity: [v[9], v[10], v[11]],
        drag: v[12],
        size: [v[13], v[14]],
        color_start: [v[15], v[16], v[17], v[18]],
        color_end: [v[19], v[20], v[21], v[22]],
    };
    settings.validate()?;
    scene.particle_emitters.push(SceneParticleEmitter {
        object,
        seed,
        autostart,
        settings,
    });
    Ok(())
}
