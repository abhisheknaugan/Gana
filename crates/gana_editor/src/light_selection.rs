use crate::math::{Camera, Frustum, V3};
use gana_core::PointLight;

/// Uniform-array budget for each local light type in the Windows preview.
pub const PREVIEW_LIGHTS: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LightSelection {
    indices: [usize; PREVIEW_LIGHTS],
    count: usize,
}

impl LightSelection {
    pub fn indices(&self) -> &[usize] {
        &self.indices[..self.count]
    }
}

/// Select conservatively by influence sphere, then estimated brightness at the
/// camera. Spots use their enclosing sphere so a cone cannot be culled early.
/// Previously selected lights get a small priority bonus to reduce switching.
pub fn select(
    lights: impl Iterator<Item = PointLight>,
    camera: Camera,
    frustum: &Frustum,
    previous: LightSelection,
    focused: Option<usize>,
) -> LightSelection {
    let mut result = LightSelection::default();
    let mut scores = [0.; PREVIEW_LIGHTS];
    for (index, light) in lights.enumerate() {
        let center = V3::from(light.position);
        if light.intensity <= 0.
            || light.color == [0.; 3]
            || !frustum.intersects_sphere(center, light.radius)
        {
            continue;
        }
        let distance_squared = (center - camera.position).dot(center - camera.position);
        let radius_squared = light.radius * light.radius;
        let brightness = light.color[0].max(light.color[1]).max(light.color[2]);
        let mut score =
            light.intensity * brightness * radius_squared / (distance_squared + radius_squared);
        if previous.indices().contains(&index) {
            score *= 1.1;
        }
        if focused == Some(index) {
            score = f32::MAX;
        }
        if !score.is_finite() || score <= 0. {
            continue;
        }
        let position = (0..result.count)
            .find(|&i| score > scores[i])
            .unwrap_or(result.count);
        if position >= PREVIEW_LIGHTS {
            continue;
        }
        let end = result.count.min(PREVIEW_LIGHTS - 1);
        for i in (position..end).rev() {
            scores[i + 1] = scores[i];
            result.indices[i + 1] = result.indices[i];
        }
        scores[position] = score;
        result.indices[position] = index;
        result.count = (result.count + 1).min(PREVIEW_LIGHTS);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::V3;

    fn camera() -> Camera {
        Camera {
            position: V3(0., 0., 0.),
            yaw: 0.,
            pitch: 0.,
            roll: 0.,
            vertical_fov: 45.,
        }
    }

    #[test]
    fn culls_outside_spheres_and_keeps_intersecting_lights() {
        let camera = camera();
        let frustum = Frustum::new(camera, 1.);
        let lights = [
            PointLight {
                position: [0., 0., -20.],
                radius: 1.,
                ..Default::default()
            },
            PointLight {
                position: [0., 0., -2.],
                radius: 4.,
                ..Default::default()
            },
            PointLight {
                position: [0., 0., 10.],
                radius: 1.,
                ..Default::default()
            },
        ];
        let selected = select(
            lights.into_iter(),
            camera,
            &frustum,
            Default::default(),
            None,
        );
        assert_eq!(selected.indices(), &[1, 2]);
    }

    #[test]
    fn selects_brightest_with_stable_ties_and_hysteresis() {
        let camera = camera();
        let frustum = Frustum::new(camera, 1.);
        let mut lights = vec![
            PointLight {
                position: [0., 0., 4.],
                ..Default::default()
            };
            6
        ];
        lights[5].intensity = 20.;
        let first = select(
            lights.iter().copied(),
            camera,
            &frustum,
            Default::default(),
            None,
        );
        assert_eq!(first.indices(), &[5, 0, 1, 2]);
        lights[3].intensity = 8.5;
        let second = select(lights.iter().copied(), camera, &frustum, first, None);
        assert_eq!(second.indices(), &[5, 0, 1, 2]);
        lights[3].intensity = 10.;
        let third = select(lights.into_iter(), camera, &frustum, second, None);
        assert_eq!(third.indices(), &[5, 3, 0, 1]);
    }

    #[test]
    fn focused_light_is_previewed_when_it_intersects_the_view() {
        let camera = camera();
        let frustum = Frustum::new(camera, 1.);
        let mut lights = vec![
            PointLight {
                position: [0., 0., 4.],
                ..Default::default()
            };
            6
        ];
        lights[5].intensity = 0.1;
        let selected = select(
            lights.iter().copied(),
            camera,
            &frustum,
            Default::default(),
            Some(5),
        );
        assert_eq!(selected.indices()[0], 5);
        lights[5].position = [0., 0., -100.];
        let selected = select(lights.into_iter(), camera, &frustum, selected, Some(5));
        assert!(!selected.indices().contains(&5));
    }

    #[test]
    #[ignore = "manual CPU light selection benchmark"]
    fn light_selection_benchmark() {
        use std::{hint::black_box, time::Instant};
        let camera = camera();
        let frustum = Frustum::new(camera, 1.6);
        let lights: Vec<_> = (0..4096)
            .map(|i| PointLight {
                position: [(i % 64) as f32 - 32., 1., (i / 64) as f32],
                ..Default::default()
            })
            .collect();
        let start = Instant::now();
        let mut previous = LightSelection::default();
        for _ in 0..1000 {
            previous = select(
                black_box(lights.iter().copied()),
                camera,
                &frustum,
                previous,
                None,
            );
            black_box(previous);
        }
        eprintln!("4096 lights, 1000 selections: {:?}", start.elapsed());
    }
}
