//! Incremental CPU baking for terrain surface textures.
use super::{layers, maps, HeightField, TerrainSurface, Texture, TERRAIN_LAYER_COLORS};
use std::collections::VecDeque;

#[derive(Clone, Copy)]
enum Stage {
    LayerColor,
    PaintColor,
    Normal,
    Roughness,
}

/// A resumable surface bake. Each step processes at most the requested rows.
/// The input is an immutable snapshot with shared heightfield storage.
pub struct TerrainSurfaceBake {
    field: HeightField,
    defaults: Vec<[u8; 4]>,
    stages: VecDeque<Stage>,
    row: usize,
    pixels: Vec<u8>,
    color: Option<Texture>,
    normal: Option<Texture>,
    roughness: Option<Texture>,
}

impl TerrainSurfaceBake {
    pub fn requires_rows(field: &HeightField) -> bool {
        field.has_layer_maps() || field.paint_weights().is_some()
    }

    pub fn new(field: &HeightField) -> Self {
        let mut stages = VecDeque::new();
        if field.has_layer_maps() {
            stages.push_back(Stage::LayerColor);
            if field.normal_layers.iter().any(Option::is_some) {
                stages.push_back(Stage::Normal);
            }
            if field.roughness_layers.iter().any(Option::is_some) {
                stages.push_back(Stage::Roughness);
            }
        } else if field.paint.is_some() {
            stages.push_back(Stage::PaintColor);
        }
        let defaults = if field.has_layer_maps() && field.paint.is_none() {
            vec![[255, 0, 0, 0]; field.width * field.depth]
        } else {
            Vec::new()
        };
        Self {
            field: field.clone(),
            defaults,
            stages,
            row: 0,
            pixels: Vec::new(),
            color: None,
            normal: None,
            roughness: None,
        }
    }

    pub fn remaining_rows(&self) -> usize {
        self.stages
            .iter()
            .map(|stage| match stage {
                Stage::PaintColor => self.field.dimensions().1,
                _ => layers::PREVIEW_SIDE,
            })
            .sum::<usize>()
            - self.row
    }

    /// Process up to `max_rows` across all textures. Returns true when ready.
    /// Texture finalization also hashes the completed pixel buffer.
    pub fn step(&mut self, max_rows: usize) -> Result<bool, String> {
        let mut remaining = max_rows;
        while remaining > 0 {
            let Some(&stage) = self.stages.front() else {
                break;
            };
            let (width, height, _) = self.field.dimensions();
            let (out_width, out_height) = match stage {
                Stage::PaintColor => (width, height),
                _ => (layers::PREVIEW_SIDE, layers::PREVIEW_SIDE),
            };
            if self.row == 0 {
                self.pixels.reserve(out_width * out_height * 4);
            }
            let end = self.row + remaining.min(out_height - self.row);
            let rows = self.row..end;
            let weights = self.field.paint_weights().unwrap_or(&self.defaults);
            match stage {
                Stage::LayerColor => layers::bake_rows(
                    &self.field.layers,
                    weights,
                    width,
                    height,
                    self.field.layer_tiles,
                    rows,
                    &mut self.pixels,
                ),
                Stage::Normal | Stage::Roughness => {
                    let normal = matches!(stage, Stage::Normal);
                    let maps = if normal {
                        &self.field.normal_layers
                    } else {
                        &self.field.roughness_layers
                    };
                    maps::bake_rows(
                        maps,
                        weights,
                        (width, height),
                        self.field.layer_tiles,
                        normal,
                        rows,
                        &mut self.pixels,
                    );
                }
                Stage::PaintColor => {
                    for z in rows {
                        for pixel in &weights[z * width..(z + 1) * width] {
                            let channels: [f32; 3] = std::array::from_fn(|channel| {
                                (0..4)
                                    .map(|layer| {
                                        TERRAIN_LAYER_COLORS[layer][channel]
                                            * f32::from(pixel[layer])
                                            / 255.
                                    })
                                    .sum()
                            });
                            for linear in channels {
                                let srgb = if linear <= 0.0031308 {
                                    linear * 12.92
                                } else {
                                    1.055 * linear.powf(1. / 2.4) - 0.055
                                };
                                self.pixels.push((srgb.clamp(0., 1.) * 255.).round() as u8);
                            }
                            self.pixels.push(255);
                        }
                    }
                }
            }
            remaining -= end - self.row;
            self.row = end;
            if self.row == out_height {
                let texture = Texture::new(
                    out_width as u32,
                    out_height as u32,
                    std::mem::take(&mut self.pixels),
                )?;
                match stage {
                    Stage::LayerColor | Stage::PaintColor => self.color = Some(texture),
                    Stage::Normal => self.normal = Some(texture),
                    Stage::Roughness => self.roughness = Some(texture),
                }
                self.stages.pop_front();
                self.row = 0;
            }
        }
        Ok(self.stages.is_empty())
    }

    /// Assemble the surface after all rows have been processed.
    pub fn finish(self) -> Result<TerrainSurface, String> {
        if !self.stages.is_empty() {
            return Err("Terrain surface bake is incomplete".into());
        }
        TerrainSurface::from_bakes(&self.field, self.color, self.normal, self.roughness)
    }
}
