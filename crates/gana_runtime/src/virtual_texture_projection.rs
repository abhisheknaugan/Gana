//! Conservative projected requests for visible virtual material bindings.
use crate::{
    RenderBatch, SceneVirtualTextures, TexturePage, TextureProjection, VirtualTextureInfo,
};
use gana_core::Scene;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

/// Keep only the best requests while scanning potentially many visible meshes.
struct TopRequests {
    limit: usize,
    pages: BTreeMap<TexturePage, (bool, u32)>,
    ranks: BTreeSet<(bool, u32, Reverse<TexturePage>)>,
}

impl TopRequests {
    fn new(limit: usize) -> Self {
        Self {
            limit,
            pages: BTreeMap::new(),
            ranks: BTreeSet::new(),
        }
    }

    fn insert(&mut self, page: TexturePage, missing: bool, priority: f32) {
        if self.limit == 0 {
            return;
        }
        let rank = (missing, priority.to_bits());
        if let Some(&old) = self.pages.get(&page) {
            if rank <= old {
                return;
            }
            self.ranks.remove(&(old.0, old.1, Reverse(page)));
        }
        self.pages.insert(page, rank);
        self.ranks.insert((rank.0, rank.1, Reverse(page)));
        if self.pages.len() > self.limit {
            if let Some((_, _, Reverse(victim))) = self.ranks.pop_first() {
                self.pages.remove(&victim);
            }
        }
    }

    fn finish(self) -> Vec<(TexturePage, f32)> {
        self.ranks
            .into_iter()
            .rev()
            .map(|(_, priority, Reverse(page))| (page, f32::from_bits(priority)))
            .collect()
    }
}

// Include a texel of padding for bilinear filtering and wrap across UV seams.
fn axis_pages(min: f32, max: f32, dimension: u32, tile: u32, limit: usize) -> Option<Vec<u32>> {
    let count = dimension.div_ceil(tile);
    let span = max - min;
    if !span.is_finite() || span >= 1. || span < 0. {
        return (count as usize <= limit).then(|| (0..count).collect());
    }
    let start = f64::from(min.rem_euclid(1.));
    let end = start + f64::from(span);
    let dimension = i64::from(dimension);
    let tile = i64::from(tile);
    let mut pages = BTreeSet::new();
    for shift in [-1., 0., 1.] {
        let lo = ((start + shift) * dimension as f64 - 1.).floor() as i64;
        let hi = ((end + shift) * dimension as f64 + 1.).floor() as i64;
        let lo = lo.max(0);
        let hi = hi.min(dimension - 1);
        if lo <= hi {
            for page in lo / tile..=hi / tile {
                pages.insert(page as u32);
                if pages.len() > limit {
                    return None;
                }
            }
        }
    }
    Some(pages.into_iter().collect())
}

fn requested_mip(info: VirtualTextureInfo, pixels: [f32; 2]) -> u8 {
    let footprint =
        (info.width as f32 / pixels[0].max(1.)).max(info.height as f32 / pixels[1].max(1.));
    footprint.max(1.).log2().floor().min(f32::from(info.root())) as u8
}

// Coarsen the request when the visible working set cannot fit the slot budget.
// Reserve room for ancestors so a moving camera does not continuously evict
// and reload an oversized fine mip.
fn budgeted_axes(
    info: VirtualTextureInfo,
    bounds: [[f32; 2]; 2],
    mut mip: u8,
    slots: usize,
) -> (u8, Vec<u32>, Vec<u32>) {
    loop {
        let scale = 1u32 << mip;
        let axis_limit = (slots / 2).max(1);
        let xs = axis_pages(
            bounds[0][0],
            bounds[1][0],
            info.width.div_ceil(scale),
            info.tile,
            axis_limit,
        );
        let ys = axis_pages(
            bounds[0][1],
            bounds[1][1],
            info.height.div_ceil(scale),
            info.tile,
            axis_limit,
        );
        if let (Some(xs), Some(ys)) = (xs, ys) {
            let pages = xs.len().saturating_mul(ys.len());
            if mip == info.root() || pages.saturating_mul(2) <= slots {
                return (mip, xs, ys);
            }
        }
        mip += 1;
    }
}

pub(crate) struct RequestView<'a> {
    pub scene: &'a Scene,
    pub geometry: &'a Scene,
    pub batches: &'a [RenderBatch],
    pub matrix: [f32; 16],
    pub viewport: [u32; 2],
}

#[derive(Default)]
pub(crate) struct RequestPlanner {
    projection: TextureProjection,
    bounds: BTreeMap<u64, [[f32; 2]; 2]>,
    frame: u64,
}

impl RequestPlanner {
    /// Plan bounded requests using visible batches and conservative mesh UV bounds.
    /// A rotating starting page distributes work across large UV ranges over frames.
    pub fn plan(
        &mut self,
        registry: &SceneVirtualTextures,
        view: RequestView<'_>,
        limit: usize,
        slots: usize,
    ) -> Result<Vec<(TexturePage, f32)>, String> {
        let RequestView {
            scene,
            geometry,
            batches,
            matrix,
            viewport,
        } = view;
        self.frame = self.frame.wrapping_add(1);
        let mut by_mesh = BTreeMap::<u64, BTreeSet<u64>>::new();
        for binding in &scene.virtual_texture_bindings {
            if let Some(id) = registry.texture(binding.mesh, binding.material, binding.channel) {
                by_mesh.entry(binding.mesh).or_default().insert(id);
            }
        }
        let relevant: Vec<_> = batches
            .iter()
            .filter(|batch| by_mesh.contains_key(&batch.mesh))
            .cloned()
            .collect();
        self.projection
            .update(geometry, &relevant, matrix, viewport)?;
        let meshes: BTreeSet<_> = relevant.iter().map(|batch| batch.mesh).collect();
        let visible_textures: BTreeSet<_> = meshes
            .iter()
            .filter_map(|mesh| by_mesh.get(mesh))
            .flat_map(|ids| ids.iter().copied())
            .collect();
        let available = slots.saturating_sub(registry.textures().count());
        let share = available / visible_textures.len().max(1);
        let mut candidates = TopRequests::new(limit);
        for &mesh in &meshes {
            let Some(textures) = by_mesh.get(&mesh) else {
                continue;
            };
            let Some(pixels) = self.projection.pixels(mesh) else {
                continue;
            };
            let asset = geometry.asset(mesh).ok_or("Missing virtual texture mesh")?;
            let bounds = *self.bounds.entry(mesh).or_insert_with(|| {
                let mut bounds = [[f32::INFINITY; 2], [f32::NEG_INFINITY; 2]];
                for uv in asset.mesh.texcoords() {
                    for axis in 0..2 {
                        bounds[0][axis] = bounds[0][axis].min(uv[axis]);
                        bounds[1][axis] = bounds[1][axis].max(uv[axis]);
                    }
                }
                if asset.mesh.texcoords().is_empty() {
                    [[0.; 2], [1.; 2]]
                } else {
                    bounds
                }
            });
            for &texture in textures {
                let info = registry
                    .info(texture)
                    .ok_or("Missing virtual texture metadata")?;
                let (mip, xs, ys) = budgeted_axes(info, bounds, requested_mip(info, pixels), share);
                if mip == info.root() {
                    continue;
                }
                let total = xs.len().saturating_mul(ys.len());
                if total == 0 {
                    continue;
                }
                let start = (self.frame.wrapping_mul(limit as u64) % total as u64) as usize;
                let priority = (pixels[0] * pixels[1]).clamp(1., 1e12) / total as f32;
                for offset in 0..total.min(limit) {
                    let index = (start + offset) % total;
                    let page = TexturePage {
                        texture,
                        mip,
                        x: xs[index % xs.len()],
                        y: ys[index / xs.len()],
                    };
                    candidates.insert(page, !registry.is_resident(page), priority);
                }
            }
        }
        self.bounds.retain(|id, _| meshes.contains(id));
        Ok(candidates.finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct BenchmarkSource;
    impl gana_core::VirtualTextureSource for BenchmarkSource {
        fn dimensions(&self) -> (u32, u32, u32) {
            (4096, 4096, 256)
        }
        fn usage(&self) -> gana_core::TextureUsage {
            gana_core::TextureUsage::Color
        }
        fn read_page(&self, _: u8, _: u32, _: u32) -> Result<gana_core::Texture, String> {
            gana_core::Texture::new(256, 256, [255; 4].repeat(256 * 256))
        }
    }

    #[test]
    fn wrapped_bounds_include_filter_neighbors_and_non_power_of_two_edges() {
        assert_eq!(axis_pages(0.98, 1.02, 100, 32, 4), Some(vec![0, 3]));
        assert_eq!(axis_pages(-2., 0., 100, 32, 4), Some(vec![0, 1, 2, 3]));
        assert_eq!(axis_pages(0.4, 0.41, 100, 32, 4), Some(vec![1]));
        assert_eq!(axis_pages(-2., 0., 1 << 20, 4, 16), None);
        assert_eq!(axis_pages(0.01, 0.99, 1 << 20, 4, 16), None);
    }

    #[test]
    fn projected_mip_tracks_screen_footprint_and_clamps_to_root() {
        let info = VirtualTextureInfo {
            width: 4096,
            height: 2048,
            tile: 256,
        };
        assert_eq!(requested_mip(info, [4096., 2048.]), 0);
        assert_eq!(requested_mip(info, [1024., 512.]), 2);
        assert_eq!(requested_mip(info, [1., 1.]), 4);
    }

    #[test]
    fn working_set_coarsens_when_residency_is_small() {
        let info = VirtualTextureInfo {
            width: 4096,
            height: 4096,
            tile: 256,
        };
        let (mip, xs, ys) = budgeted_axes(info, [[0., 0.], [1., 1.]], 0, 16);
        assert_eq!(mip, 3);
        assert_eq!(xs.len() * ys.len(), 4);
        assert_eq!(
            budgeted_axes(info, [[0., 0.], [1., 1.]], 0, 0).0,
            info.root()
        );
    }

    #[test]
    fn request_selection_is_bounded_and_prioritizes_missing_pages() {
        let page = |x| TexturePage {
            texture: 1,
            mip: 0,
            x,
            y: 0,
        };
        let mut requests = TopRequests::new(2);
        requests.insert(page(0), false, 100.);
        requests.insert(page(1), true, 1.);
        requests.insert(page(2), true, 2.);
        requests.insert(page(2), true, 3.);
        assert_eq!(requests.finish(), vec![(page(2), 3.), (page(1), 1.)]);
    }

    #[test]
    #[ignore = "run in release to measure projected request planning"]
    fn projected_virtual_requests_scale_benchmark() {
        use gana_core::{
            Affine, Material, MaterialTextureChannel, Mesh, MeshAsset, VirtualTextureBinding,
        };
        use std::{hint::black_box, sync::Arc, time::Instant};
        let mut scene = Scene::default();
        let mut batches = Vec::new();
        for index in 0..32 {
            let mesh = Mesh::new(
                vec![[0.; 3], [1. + index as f32 * 0.01, 0., 0.], [0., 1., 0.]],
                vec![[0, 1, 2]],
            )
            .unwrap()
            .with_materials(vec![Material::default()], vec![0])
            .unwrap();
            let id = scene
                .add_asset(MeshAsset::new(format!("Mesh {index}"), mesh).unwrap())
                .unwrap();
            scene
                .set_virtual_texture_binding(VirtualTextureBinding {
                    mesh: id,
                    material: 0,
                    channel: MaterialTextureChannel::BaseColor,
                    manifest: format!("texture-{index}/pages.gvt"),
                })
                .unwrap();
            batches.push(RenderBatch {
                mesh: id,
                material: None,
                mirrored: false,
                instances: (0..32)
                    .map(|object| crate::RenderInstance {
                        object,
                        world: Affine::from_transform(&Default::default()),
                    })
                    .collect(),
            });
        }
        let registry =
            SceneVirtualTextures::new(&scene, 1024, 16, |_| Ok(Arc::new(BenchmarkSource))).unwrap();
        let matrix = std::array::from_fn(|i| if i % 5 == 0 { 1. } else { 0. });
        let mut planner = RequestPlanner::default();
        let mut times = Vec::new();
        for _ in 0..100 {
            let start = Instant::now();
            let requests = planner
                .plan(
                    &registry,
                    RequestView {
                        scene: &scene,
                        geometry: &scene,
                        batches: &batches,
                        matrix,
                        viewport: [1920, 1080],
                    },
                    16,
                    1024,
                )
                .unwrap();
            assert_eq!(black_box(requests).len(), 16);
            times.push(start.elapsed());
        }
        times.sort();
        println!(
            "32 textures, 1024 instances, 100 frames: median {:?}, p95 {:?}",
            times[50], times[95]
        );
    }
}
