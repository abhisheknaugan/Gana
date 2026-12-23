use crate::math::{Camera, Frustum, V3};
use gana_core::PointLight;
pub use gana_runtime::LocalLightSelection as LightSelection;
#[cfg(windows)]
pub use gana_runtime::MAX_SELECTED_LIGHTS as PREVIEW_LIGHTS;

pub fn select(
    lights: impl Iterator<Item = PointLight>,
    camera: Camera,
    frustum: &Frustum,
    previous: LightSelection,
    focused: Option<usize>,
) -> LightSelection {
    gana_runtime::select_local_lights(
        lights,
        camera.position.array(),
        |position, radius| frustum.intersects_sphere(V3::from(position), radius),
        previous,
        focused,
    )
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
