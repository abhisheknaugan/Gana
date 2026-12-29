//! Incremental CPU baking for terrain surface textures.
use super::{layers, maps, HeightField, TerrainSurface, Texture, TERRAIN_LAYER_COLORS};
use crate::texture::TextureBuilder;
use std::collections::VecDeque;

#[derive(Clone, Copy)]
enum Stage {
    LayerColor,
    PaintColor,
    Normal,
    Roughness,
    Weights,
}

/// A resumable surface bake. Each step processes at most the requested rows.
/// The input is an immutable snapshot with shared heightfield storage.
pub struct TerrainSurfaceBake {
    field: HeightField,
    stages: VecDeque<Stage>,
    row: usize,
    builder: Option<TextureBuilder>,
    color: Option<Texture>,
    normal: Option<Texture>,
    roughness: Option<Texture>,
    weights: Option<Texture>,
    last_paint_color: Option<([u8; 4], [u8; 4])>,
    layer_color: Option<layers::LayerColorBake>,
    map_bake: Option<maps::MapBake>,
    weight_sampler: Option<layers::WeightSampler>,
}

fn paint_color(pixel: [u8; 4]) -> [u8; 4] {
    let channels: [f32; 3] = std::array::from_fn(|channel| {
        (0..4)
            .map(|layer| TERRAIN_LAYER_COLORS[layer][channel] * f32::from(pixel[layer]) / 255.)
            .sum()
    });
    let [r, g, b] = channels.map(|linear| {
        let srgb = if linear <= 0.0031308 {
            linear * 12.92
        } else {
            1.055 * linear.powf(1. / 2.4) - 0.055
        };
        (srgb.clamp(0., 1.) * 255.).round() as u8
    });
    [r, g, b, 255]
}

fn cached_paint_color(pixel: [u8; 4], last: &mut Option<([u8; 4], [u8; 4])>) -> [u8; 4] {
    match *last {
        Some((weight, color)) if weight == pixel => color,
        _ => {
            let color = paint_color(pixel);
            *last = Some((pixel, color));
            color
        }
    }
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
        if !stages.is_empty() {
            stages.push_back(Stage::Weights);
        }
        let (width, depth, _) = field.dimensions();
        Self {
            field: field.clone(),
            stages,
            row: 0,
            builder: None,
            color: None,
            normal: None,
            roughness: None,
            weights: None,
            last_paint_color: None,
            layer_color: None,
            map_bake: None,
            weight_sampler: field
                .has_layer_maps()
                .then(|| layers::WeightSampler::new(width, depth)),
        }
    }

    pub fn remaining_rows(&self) -> usize {
        self.stages
            .iter()
            .map(|stage| match stage {
                Stage::PaintColor | Stage::Weights => self.field.dimensions().1,
                _ => layers::PREVIEW_SIDE,
            })
            .sum::<usize>()
            - self.row
    }

    /// Process up to `max_rows` across all textures. Returns true when ready.
    /// Pixel hashing advances with the rows and finalization takes ownership of the buffer.
    pub fn step(&mut self, max_rows: usize) -> Result<bool, String> {
        let mut remaining = max_rows;
        while remaining > 0 {
            let Some(&stage) = self.stages.front() else {
                break;
            };
            let (width, height, _) = self.field.dimensions();
            let (out_width, out_height) = match stage {
                Stage::PaintColor | Stage::Weights => (width, height),
                _ => (layers::PREVIEW_SIDE, layers::PREVIEW_SIDE),
            };
            if self.row == 0 {
                self.builder = Some(TextureBuilder::new(out_width as u32, out_height as u32)?);
                if matches!(stage, Stage::LayerColor) {
                    self.layer_color = Some(layers::LayerColorBake::new(
                        &self.field.layers,
                        self.field.layer_tiles,
                    ));
                }
                if matches!(stage, Stage::Normal | Stage::Roughness) {
                    let maps = if matches!(stage, Stage::Normal) {
                        &self.field.normal_layers
                    } else {
                        &self.field.roughness_layers
                    };
                    self.map_bake = Some(maps::MapBake::new(maps, self.field.layer_tiles));
                }
            }
            let end = self.row + remaining.min(out_height - self.row);
            let rows = self.row..end;
            let weights = self.field.paint_weights();
            let last_paint_color = &mut self.last_paint_color;
            self.builder
                .as_mut()
                .unwrap()
                .append_with(|pixels| -> Result<(), String> {
                    match stage {
                        Stage::LayerColor => self.layer_color.as_ref().unwrap().bake_rows(
                            weights,
                            self.weight_sampler.as_ref().unwrap(),
                            rows,
                            pixels,
                        ),
                        Stage::Normal | Stage::Roughness => {
                            let normal = matches!(stage, Stage::Normal);
                            self.map_bake.as_ref().unwrap().bake_rows(
                                weights,
                                self.weight_sampler.as_ref().unwrap(),
                                normal,
                                rows,
                                pixels,
                            );
                        }
                        Stage::PaintColor => {
                            let weights = weights.ok_or("Missing terrain paint weights")?;
                            for z in rows {
                                for pixel in &weights[z * width..(z + 1) * width] {
                                    let color = cached_paint_color(*pixel, last_paint_color);
                                    pixels.extend_from_slice(&color);
                                }
                            }
                        }
                        Stage::Weights => {
                            for z in rows {
                                if let Some(weights) = weights {
                                    for weight in &weights[z * width..(z + 1) * width] {
                                        pixels.extend_from_slice(weight);
                                    }
                                } else {
                                    for _ in 0..width {
                                        pixels.extend_from_slice(
                                            &super::super::DEFAULT_TERRAIN_WEIGHTS,
                                        );
                                    }
                                }
                            }
                        }
                    }
                    Ok(())
                })?;
            remaining -= end - self.row;
            self.row = end;
            if self.row == out_height {
                let texture = self.builder.take().unwrap().finish()?;
                match stage {
                    Stage::LayerColor => {
                        self.color = Some(texture);
                        self.layer_color = None;
                    }
                    Stage::PaintColor => self.color = Some(texture),
                    Stage::Normal => {
                        self.normal = Some(texture);
                        self.map_bake = None;
                    }
                    Stage::Roughness => {
                        self.roughness = Some(texture);
                        self.map_bake = None;
                    }
                    Stage::Weights => self.weights = Some(texture),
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
        TerrainSurface::from_bakes(
            &self.field,
            self.color,
            self.normal,
            self.roughness,
            self.weights,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_paint_colors_match_direct_bake_across_steps() {
        let mut field = HeightField::flat(17, 13, 1., 0.).unwrap();
        let weights: Vec<_> = (0..17 * 13)
            .map(|i| match i / 17 % 4 {
                0 | 1 => [255, 0, 0, 0],
                2 => [i as u8, 0, 0, 255 - i as u8],
                _ => [0, 128, 127, 0],
            })
            .collect();
        field.set_paint_weights(weights.clone()).unwrap();
        let mut bake = TerrainSurfaceBake::new(&field);
        while !bake.step(1).unwrap() {}
        let surface = bake.finish().unwrap();
        let expected: Vec<_> = weights.into_iter().flat_map(paint_color).collect();
        assert_eq!(surface.textures[0].pixels(), expected);
    }

    #[test]
    #[ignore = "manual paint color conversion timing"]
    fn benchmark_repeated_paint_colors() {
        use std::{hint::black_box, time::Instant};
        let weights: Vec<_> = (0..257 * 257)
            .map(|i| {
                if i % 257 == 0 {
                    [128, 127, 0, 0]
                } else {
                    [255, 0, 0, 0]
                }
            })
            .collect();
        let start = Instant::now();
        let direct: Vec<_> = weights.iter().copied().flat_map(paint_color).collect();
        let full = start.elapsed();
        let start = Instant::now();
        let mut last = None;
        let cached: Vec<_> = weights
            .iter()
            .copied()
            .flat_map(|pixel| cached_paint_color(pixel, &mut last))
            .collect();
        let elapsed = start.elapsed();
        assert_eq!(black_box(direct), black_box(cached));
        eprintln!("257 by 257 repeated paint colors, debug: direct {full:?}, cached {elapsed:?}");
    }
}
