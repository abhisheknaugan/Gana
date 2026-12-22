//! Versioned scene particle records.
use crate::{ParticleSettings, Scene, SceneParticleEmitter, MAX_SCENE_PARTICLE_EMITTERS};
use std::{collections::HashMap, fmt::Write};

pub(crate) fn encode(scene: &Scene, out: &mut String) -> Result<(), String> {
    scene.validate_particles()?;
    let mut textures: HashMap<u64, crate::Texture> = HashMap::new();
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
        if let Some(texture) = &s.sprite_texture {
            let id = texture.content_id();
            if let Some(existing) = textures.get(&id) {
                if existing != texture {
                    return Err("Particle texture ID collision".into());
                }
                write!(out, " texture-ref:{id:016x}").map_err(|e| e.to_string())?;
            } else {
                if out.len().saturating_add(texture.pixels().len() * 2 + 32)
                    > crate::scene_io::MAX_SCENE_BYTES
                {
                    return Err("Scene exceeds the 32 MB limit".into());
                }
                write!(out, " texture:{}:{}:", texture.width(), texture.height())
                    .map_err(|e| e.to_string())?;
                for byte in texture.pixels() {
                    write!(out, "{byte:02x}").map_err(|e| e.to_string())?;
                }
                textures.insert(id, texture.clone());
            }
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

pub(crate) fn decode_line(
    line: &str,
    scene: &mut Scene,
    version: u32,
    textures: &mut HashMap<u64, crate::Texture>,
) -> Result<(), String> {
    let p: Vec<_> = line.split_whitespace().collect();
    if p.len() < 28 || p.len() > 32 {
        return Err("Invalid particle record length".into());
    }
    let mut sprite = crate::ParticleSprite::Square;
    let mut inherit_velocity = None;
    let mut emission_radius = None;
    let mut sprite_texture = None;
    for token in &p[28..] {
        if *token == "soft" && version >= 36 && sprite == crate::ParticleSprite::Square {
            sprite = crate::ParticleSprite::Soft;
        } else if version >= 39 && sprite_texture.is_none() && token.starts_with("texture:") {
            let parts: Vec<_> = token[8..].split(':').collect();
            if parts.len() != 3 {
                return Err("Invalid particle sprite texture".into());
            }
            let width: u32 = parts[0].parse().map_err(|_| "Invalid sprite width")?;
            let height: u32 = parts[1].parse().map_err(|_| "Invalid sprite height")?;
            let hex = parts[2];
            if width == 0
                || height == 0
                || width > 256
                || height > 256
                || hex.len() != width as usize * height as usize * 8
                || !hex.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err("Invalid particle sprite texture".into());
            }
            let pixels = hex
                .as_bytes()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| {
                    u8::from_str_radix(
                        std::str::from_utf8(pair).map_err(|_| "Invalid sprite hex")?,
                        16,
                    )
                    .map_err(|_| "Invalid sprite hex")
                })
                .collect::<Result<Vec<_>, _>>()?;
            let texture = crate::Texture::new(width, height, pixels)?;
            let id = texture.content_id();
            if textures.get(&id).is_some_and(|old| old != &texture) {
                return Err("Particle texture ID collision".into());
            }
            textures.insert(id, texture.clone());
            sprite_texture = Some(texture);
        } else if version >= 40 && sprite_texture.is_none() && token.starts_with("texture-ref:") {
            let id = &token[12..];
            if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("Invalid particle texture reference".into());
            }
            let id =
                u64::from_str_radix(id, 16).map_err(|_| "Invalid particle texture reference")?;
            sprite_texture = Some(
                textures
                    .get(&id)
                    .ok_or("Unknown particle texture reference")?
                    .clone(),
            );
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
        sprite_texture,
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
