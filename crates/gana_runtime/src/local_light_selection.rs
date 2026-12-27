use gana_core::PointLight;

/// Maximum lights of one type in the uniform-array rendering path.
pub const MAX_SELECTED_LIGHTS: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocalLightSelection {
    indices: [usize; MAX_SELECTED_LIGHTS],
    count: usize,
    eligible: usize,
}

impl LocalLightSelection {
    pub fn indices(&self) -> &[usize] {
        &self.indices[..self.count]
    }

    /// Visible lights with a positive, finite selection score.
    pub fn eligible(&self) -> usize {
        self.eligible
    }
}

/// Select local lights using a shared score and a small retention bonus.
/// The caller supplies its conservative visibility test.
pub fn select_local_lights(
    lights: impl Iterator<Item = PointLight>,
    camera: [f32; 3],
    mut intersects: impl FnMut([f32; 3], f32) -> bool,
    previous: LocalLightSelection,
    focused: Option<usize>,
) -> LocalLightSelection {
    let mut result = LocalLightSelection::default();
    let mut scores = [0.; MAX_SELECTED_LIGHTS];
    for (index, light) in lights.enumerate() {
        if light.intensity <= 0.
            || light.color == [0.; 3]
            || !intersects(light.position, light.radius)
        {
            continue;
        }
        let d = [
            light.position[0] - camera[0],
            light.position[1] - camera[1],
            light.position[2] - camera[2],
        ];
        let distance_squared = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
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
        result.eligible += 1;
        let position = (0..result.count)
            .find(|&i| score > scores[i])
            .unwrap_or(result.count);
        if position >= MAX_SELECTED_LIGHTS {
            continue;
        }
        let end = result.count.min(MAX_SELECTED_LIGHTS - 1);
        for i in (position..end).rev() {
            scores[i + 1] = scores[i];
            result.indices[i + 1] = result.indices[i];
        }
        scores[position] = score;
        result.indices[position] = index;
        result.count = (result.count + 1).min(MAX_SELECTED_LIGHTS);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_respects_visibility_focus_and_retention() {
        let mut lights = vec![
            PointLight {
                position: [0., 0., 4.],
                ..Default::default()
            };
            6
        ];
        lights[5].intensity = 20.;
        let first = select_local_lights(
            lights.iter().copied(),
            [0.; 3],
            |_, _| true,
            Default::default(),
            None,
        );
        assert_eq!(first.indices(), &[5, 0, 1, 2]);
        lights[3].intensity = 1.05;
        let next = select_local_lights(lights.iter().copied(), [0.; 3], |_, _| true, first, None);
        assert_eq!(next.indices(), first.indices());
        let focused =
            select_local_lights(lights.iter().copied(), [0.; 3], |_, _| true, next, Some(3));
        assert_eq!(focused.indices()[0], 3);
        let hidden =
            select_local_lights(lights.into_iter(), [0.; 3], |_, _| false, focused, Some(3));
        assert!(hidden.indices().is_empty());
    }
}
