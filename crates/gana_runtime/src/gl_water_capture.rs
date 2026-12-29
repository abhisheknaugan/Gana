//! Reusable opaque color and depth snapshots for screen-space water.
use crate::GlTextureApi;
use std::{marker::PhantomData, rc::Rc};

pub type GlCopyTextureSubImage = unsafe extern "system" fn(u32, i32, i32, i32, i32, i32, i32, i32);
pub type GlGetInteger = unsafe extern "system" fn(u32, *mut i32);

/// Screen-space reflection quality for captured water. Distances use world units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterReflectionSettings {
    strength: f32,
    distance: f32,
    thickness: f32,
    steps: u8,
}

impl Default for WaterReflectionSettings {
    fn default() -> Self {
        Self {
            strength: 0.8,
            distance: 35.,
            thickness: 0.35,
            steps: 16,
        }
    }
}

impl WaterReflectionSettings {
    /// Reflection strength, from zero to one.
    pub fn strength(self) -> f32 {
        self.strength
    }
    /// Maximum trace distance in world units.
    pub fn distance(self) -> f32 {
        self.distance
    }
    /// Accepted depth thickness in world units.
    pub fn thickness(self) -> f32 {
        self.thickness
    }
    /// Maximum number of screen-space steps.
    pub fn steps(self) -> u8 {
        self.steps
    }

    /// Zero strength disables tracing. More steps improve coverage at higher GPU cost.
    pub fn new(strength: f32, distance: f32, thickness: f32, steps: u8) -> Result<Self, String> {
        if !(0. ..=1.).contains(&strength)
            || !distance.is_finite()
            || distance <= 0.
            || !thickness.is_finite()
            || thickness <= 0.
            || !(4..=24).contains(&steps)
        {
            return Err("Invalid water reflection settings".into());
        }
        Ok(Self {
            strength,
            distance,
            thickness,
            steps,
        })
    }

    pub(crate) fn uniforms(self) -> [f32; 4] {
        [
            self.strength,
            self.distance,
            self.thickness,
            f32::from(self.steps),
        ]
    }
}

#[derive(Clone, Copy)]
pub(crate) struct WaterSceneView {
    pub color: u32,
    pub depth: u32,
    pub viewport: [f32; 4],
    pub projection: [f32; 4],
}

pub(crate) struct GlWaterCapture {
    api: GlTextureApi,
    copy: GlCopyTextureSubImage,
    get_integer: GlGetInteger,
    textures: [u32; 2],
    size: [i32; 2],
    _thread: PhantomData<Rc<()>>,
}

/// Recover perspective view distance from OpenGL window depth. Orthographic
/// and degenerate projections use the original surface without refraction.
fn projection_depth(frame: &crate::MaterialFrame) -> Option<[f32; 4]> {
    let m = frame.view_projection;
    let row = [m[3], m[7], m[11]];
    let norm = row.iter().map(|v| v * v).sum::<f32>();
    if norm < 0.5 || (norm - 1.).abs() > 0.01 {
        return None;
    }
    let a = -(m[2] * row[0] + m[6] * row[1] + m[10] * row[2]) / norm;
    let eye_row = frame.eye.iter().zip(row).map(|(a, b)| a * b).sum::<f32>();
    let b = m[14] - a * eye_row;
    (a.is_finite() && b.is_finite() && b < 0.).then_some([a, b, 0., 0.])
}

impl GlWaterCapture {
    pub(crate) fn bytes(&self) -> usize {
        (self.size[0] as usize)
            .saturating_mul(self.size[1] as usize)
            .saturating_mul(12)
    }

    /// The supplied functions must belong to the current context through drop.
    pub(crate) unsafe fn new(
        api: GlTextureApi,
        copy: GlCopyTextureSubImage,
        get_integer: GlGetInteger,
    ) -> Self {
        Self {
            api,
            copy,
            get_integer,
            textures: [0; 2],
            size: [0; 2],
            _thread: PhantomData,
        }
    }

    pub(crate) fn capture(
        &mut self,
        frame: &crate::MaterialFrame,
    ) -> Result<Option<WaterSceneView>, String> {
        let Some(projection) = projection_depth(frame) else {
            return Ok(None);
        };
        let mut viewport = [0; 4];
        let mut binding = 0;
        unsafe {
            (self.get_integer)(0x0ba2, viewport.as_mut_ptr());
            (self.get_integer)(0x8069, &mut binding);
        }
        let [x, y, width, height] = viewport;
        if x < 0 || y < 0 || width < 2 || height < 2 {
            return Ok(None);
        }
        unsafe {
            if self.textures == [0; 2] {
                (self.api.gen_textures)(2, self.textures.as_mut_ptr());
            }
            if self.textures.contains(&0) {
                (self.api.delete_textures)(2, self.textures.as_ptr());
                self.textures = [0; 2];
                return Err("Could not allocate water capture textures".into());
            }
            for (index, texture) in self.textures.into_iter().enumerate() {
                (self.api.bind_texture)(0x0de1, texture);
                if self.size != [width, height] {
                    for (parameter, value) in [
                        (0x2801, if index == 0 { 0x2601 } else { 0x2600 }),
                        (0x2800, if index == 0 { 0x2601 } else { 0x2600 }),
                        (0x2802, 0x812f),
                        (0x2803, 0x812f),
                    ] {
                        (self.api.tex_parameter_i)(0x0de1, parameter, value);
                    }
                    let (internal, format, kind) = if index == 0 {
                        (0x881a, 0x1908, 0x1406)
                    } else {
                        (0x81a6, 0x1902, 0x1405)
                    };
                    (self.api.tex_image_2d)(
                        0x0de1,
                        0,
                        internal,
                        width,
                        height,
                        0,
                        format,
                        kind,
                        std::ptr::null(),
                    );
                }
                (self.copy)(0x0de1, 0, 0, 0, x, y, width, height);
            }
            (self.api.bind_texture)(0x0de1, binding as u32);
        }
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            self.size = [0; 2];
            return Err(format!(
                "Water framebuffer capture failed with OpenGL error 0x{error:04x}"
            ));
        }
        self.size = [width, height];
        Ok(Some(WaterSceneView {
            color: self.textures[0],
            depth: self.textures[1],
            viewport: viewport.map(|v| v as f32),
            projection,
        }))
    }
}

impl Drop for GlWaterCapture {
    fn drop(&mut self) {
        if self.textures != [0; 2] {
            unsafe { (self.api.delete_textures)(2, self.textures.as_ptr()) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reflection_settings_validate_cost_and_numeric_inputs() {
        assert!(WaterReflectionSettings::new(0., 20., 0.2, 4).is_ok());
        assert!(WaterReflectionSettings::new(1., 50., 1., 24).is_ok());
        for (strength, distance, thickness, steps) in [
            (f32::NAN, 1., 1., 8),
            (1.1, 1., 1., 8),
            (1., 0., 1., 8),
            (1., 1., f32::INFINITY, 8),
            (1., 1., 1., 3),
            (1., 1., 1., 25),
        ] {
            assert!(WaterReflectionSettings::new(strength, distance, thickness, steps).is_err());
        }
    }

    #[test]
    fn perspective_depth_reconstructs_translated_camera_distances() {
        for position in [[0.; 3], [120., -35., 81.]] {
            let camera = crate::RenderCamera::from_pose(
                crate::CameraPose {
                    position,
                    forward: [0.3, -0.4, -0.8],
                },
                1.,
                [128, 128],
                [0.1, 1000.],
            )
            .unwrap();
            let frame = camera
                .material_frame(gana_core::SceneLighting::default())
                .unwrap();
            let [a, b, _, _] = projection_depth(&frame).unwrap();
            let m = frame.view_projection;
            let forward = camera.forward();
            for distance in [0.2, 1., 10., 100.] {
                let p: [f32; 3] = std::array::from_fn(|i| position[i] + forward[i] * distance);
                let row = |r: usize| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r];
                let depth = (row(2) / row(3) + 1.) * 0.5;
                let recovered = b / (2. * depth - 1. + a);
                assert!(
                    (recovered - distance).abs() < distance * 0.005 + 0.001,
                    "{distance}: {recovered}"
                );
            }
        }
    }
}
