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

// Cover the four-tap footprint and bilinear neighbors across wrapped UV seams.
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
        let lo = ((start + shift) * dimension as f64 - 3.).floor() as i64;
        let hi = ((end + shift) * dimension as f64 + 3.).floor() as i64;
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

const VIRTUAL_TRIANGLE_BUDGET: usize = 8192;

#[derive(Clone, Copy, Debug)]
struct UvGradient {
    dx: [f64; 2],
    dy: [f64; 2],
}

// Perspective-correct derivatives at the projected vertices and center.
// Invalid projections request the finest mip through the caller's fallback.
fn triangle_gradients(points: [[f32; 3]; 3], uv: [[f32; 2]; 3]) -> Option<[UvGradient; 4]> {
    let [a, b, c] = points.map(|p| p.map(f64::from));
    let uv = uv.map(|p| p.map(f64::from));
    let (x1, y1, x2, y2) = (b[0] - a[0], b[1] - a[1], c[0] - a[0], c[1] - a[1]);
    let det = x1 * y2 - x2 * y1;
    if !det.is_finite() || det.abs() < 1e-8 {
        return None;
    }
    let lx = [(y1 - y2) / det, y2 / det, -y1 / det];
    let ly = [(x2 - x1) / det, -x2 / det, x1 / det];
    let q = [a[2], b[2], c[2]];
    let gradients = std::array::from_fn(|sample| {
        let weights = if sample < 3 {
            std::array::from_fn(|i| if i == sample { 1. } else { 0. })
        } else {
            [1. / 3.; 3]
        };
        let reciprocal_w: f64 = (0..3).map(|i| weights[i] * q[i]).sum();
        let value: [f64; 2] = std::array::from_fn(|axis| {
            (0..3).map(|i| weights[i] * q[i] * uv[i][axis]).sum::<f64>() / reciprocal_w
        });
        let derivative = |lambda: [f64; 3]| {
            std::array::from_fn(|axis| {
                (0..3)
                    .map(|i| lambda[i] * q[i] * (uv[i][axis] - value[axis]))
                    .sum::<f64>()
                    / reciprocal_w
            })
        };
        UvGradient {
            dx: derivative(lx),
            dy: derivative(ly),
        }
    });
    gradients
        .iter()
        .all(|g| g.dx.iter().chain(&g.dy).all(|v| v.is_finite()))
        .then_some(gradients)
}

fn requested_mip(info: VirtualTextureInfo, gradients: Option<&[UvGradient]>) -> u8 {
    let Some(gradients) = gradients.filter(|g| !g.is_empty()) else {
        return 0;
    };
    let mut width = f64::INFINITY;
    for gradient in gradients {
        let [dx, dy] = [gradient.dx, gradient.dy]
            .map(|g| [g[0] * f64::from(info.width), g[1] * f64::from(info.height)]);
        let a = dx[0] * dx[0] + dy[0] * dy[0];
        let b = dx[0] * dx[1] + dy[0] * dy[1];
        let c = dx[1] * dx[1] + dy[1] * dy[1];
        let major = (0.5 * (a + c + (a - c).hypot(2. * b))).max(0.).sqrt();
        let minor = (dx[0] * dy[1] - dx[1] * dy[0]).abs() / major.max(1e-12);
        // Match the shader's four-tap footprint width.
        width = width.min(minor.max(major / 4.).max(1.));
    }
    width.log2().floor().min(f64::from(info.root())) as u8
}

// Bound CPU projection work. Any incomplete mesh requests full detail and
// remains subject to the existing residency budget.
fn virtual_gradients(
    scene: &Scene,
    batches: &[RenderBatch],
    matrix: [f32; 16],
    viewport: [u32; 2],
    mut budget: usize,
) -> Result<BTreeMap<u64, Option<Vec<UvGradient>>>, String> {
    let assets: BTreeMap<_, _> = scene.assets.iter().map(|a| (a.id, &a.mesh)).collect();
    let mut results = BTreeMap::<u64, Option<Vec<UvGradient>>>::new();
    let mut seen = std::collections::HashSet::new();
    for batch in batches {
        let mesh = assets
            .get(&batch.mesh)
            .ok_or("Missing virtual projection mesh")?;
        for instance in &batch.instances {
            let entry = results
                .entry(batch.mesh)
                .or_insert_with(|| Some(Vec::new()));
            if entry.is_none() {
                break;
            }
            let transform = (
                instance.world.basis.map(|column| column.map(f32::to_bits)),
                instance.world.translation.map(f32::to_bits),
            );
            if !seen.insert((batch.mesh, instance.object, transform)) {
                continue;
            }
            if mesh.texcoords().is_empty() || mesh.triangles().len() > budget {
                *entry = None;
                break;
            }
            budget -= mesh.triangles().len();
            for triangle in mesh.triangles() {
                let points = triangle.map(|i| {
                    crate::texture_projection::screen_point(
                        instance.world.point(mesh.vertices()[i as usize]),
                        matrix,
                        viewport,
                    )
                });
                let [Some(a), Some(b), Some(c)] = points else {
                    *entry = None;
                    break;
                };
                let uv = triangle.map(|i| mesh.texcoords()[i as usize]);
                let Some(gradients) = triangle_gradients([a, b, c], uv) else {
                    *entry = None;
                    break;
                };
                entry.as_mut().unwrap().extend(gradients);
            }
        }
    }
    Ok(results)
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
        // The root is pinned separately, so its immediate children need no
        // additional ancestor slots.
        let root_children = mip.saturating_add(1) == info.root();
        let axis_limit = if root_children {
            slots.max(1)
        } else {
            (slots / 2).max(1)
        };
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
            if mip == info.root()
                || (root_children && pages <= slots)
                || pages.saturating_mul(2) <= slots
            {
                return (mip, xs, ys);
            }
        }
        mip += 1;
    }
}

#[derive(Clone, Copy)]
struct TextureDemand {
    bounds: [[f32; 2]; 2],
    mip: u8,
    pixels: f32,
}

// Reused UV layouts often occur on many meshes. Page priority uses the
// maximum projected coverage, so identical demands can be merged exactly.
fn merge_demands(demands: &[TextureDemand]) -> Vec<TextureDemand> {
    let mut indices: BTreeMap<_, usize> = BTreeMap::new();
    let mut merged: Vec<TextureDemand> = Vec::new();
    for &demand in demands {
        let key = (demand.mip, demand.bounds.map(|axis| axis.map(f32::to_bits)));
        if let Some(&index) = indices.get(&key) {
            merged[index].pixels = merged[index].pixels.max(demand.pixels);
        } else {
            indices.insert(key, merged.len());
            merged.push(demand);
        }
    }
    merged
}

// Give each active texture enough room for a useful coarse page before
// distributing the remainder. Roots are reserved separately by the caller.
fn texture_shares(
    demands: &BTreeMap<u64, Vec<TextureDemand>>,
    available: usize,
) -> BTreeMap<u64, usize> {
    if demands.is_empty() || available == 0 {
        return BTreeMap::new();
    }
    let mut ranked: Vec<_> = demands
        .iter()
        .map(|(&id, patches)| {
            let coverage = patches.iter().map(|p| p.pixels).fold(0., f32::max);
            // Bucket coverage by powers of two to avoid reallocating for tiny moves.
            (coverage.to_bits() >> 23, std::cmp::Reverse(id))
        })
        .collect();
    ranked.sort_unstable_by(|a, b| b.cmp(a));
    let active = demands.len().min((available / 4).max(1));
    let base = available / active;
    let remainder = available % active;
    ranked
        .into_iter()
        .take(active)
        .enumerate()
        .map(|(index, (_, id))| (id.0, base + usize::from(index < remainder)))
        .collect()
}

// Budget the union of all visible UV patches for a texture, including the
// ancestors needed for fallback. Per-mesh budgets can oversubscribe the atlas.
fn texture_working_set(
    texture: u64,
    info: VirtualTextureInfo,
    demands: &[TextureDemand],
    slots: usize,
) -> (BTreeMap<TexturePage, f32>, u8) {
    if slots == 0 {
        let bias = demands
            .iter()
            .map(|demand| info.root().saturating_sub(demand.mip))
            .max()
            .unwrap_or(0);
        return (BTreeMap::new(), bias);
    }
    let merged = merge_demands(demands);
    budget_texture_demands(texture, info, &merged, slots)
}

fn budget_texture_demands(
    texture: u64,
    info: VirtualTextureInfo,
    demands: &[TextureDemand],
    slots: usize,
) -> (BTreeMap<TexturePage, f32>, u8) {
    for bias in 0..=info.root() {
        let mut occupied = BTreeSet::new();
        let mut leaves = BTreeMap::<TexturePage, f32>::new();
        let mut overflow = false;
        let mut effective_bias = 0;
        'demands: for demand in demands {
            let requested = demand.mip.saturating_add(bias).min(info.root());
            let (mip, xs, ys) = budgeted_axes(info, demand.bounds, requested, slots);
            effective_bias = effective_bias.max(mip.saturating_sub(demand.mip));
            if mip == info.root() {
                continue;
            }
            let total = xs.len().saturating_mul(ys.len());
            let priority = demand.pixels / total.max(1) as f32;
            for &y in &ys {
                for &x in &xs {
                    let page = TexturePage { texture, mip, x, y };
                    leaves
                        .entry(page)
                        .and_modify(|p| *p = p.max(priority))
                        .or_insert(priority);
                    let mut ancestor = page;
                    while ancestor.mip < info.root() {
                        occupied.insert(ancestor);
                        if occupied.len() > slots {
                            overflow = true;
                            break 'demands;
                        }
                        ancestor = TexturePage {
                            mip: ancestor.mip + 1,
                            x: ancestor.x / 2,
                            y: ancestor.y / 2,
                            ..ancestor
                        };
                    }
                }
            }
        }
        if !overflow {
            return (leaves, effective_bias);
        }
    }
    (BTreeMap::new(), info.root())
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
    visible: Vec<TexturePage>,
    coarsened_textures: usize,
    max_mip_bias: u8,
}

impl RequestPlanner {
    pub fn visible_pages(&self) -> &[TexturePage] {
        &self.visible
    }
    pub fn quality_pressure(&self) -> (usize, u8) {
        (self.coarsened_textures, self.max_mip_bias)
    }
    /// Plan bounded requests using visible batches and conservative mesh UV bounds.
    /// Each texture's combined visible working set is budgeted before prioritization.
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
        self.coarsened_textures = 0;
        self.max_mip_bias = 0;
        self.visible.clear();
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
        let gradients = virtual_gradients(
            geometry,
            &relevant,
            matrix,
            viewport,
            VIRTUAL_TRIANGLE_BUDGET,
        )?;
        let meshes: BTreeSet<_> = relevant.iter().map(|batch| batch.mesh).collect();
        let available = slots.saturating_sub(registry.textures().count());
        let mut demands = BTreeMap::<u64, Vec<TextureDemand>>::new();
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
                demands.entry(texture).or_default().push(TextureDemand {
                    bounds,
                    mip: requested_mip(info, gradients.get(&mesh).and_then(Option::as_deref)),
                    pixels: (pixels[0] * pixels[1]).clamp(1., 1e12),
                });
            }
        }
        let shares = texture_shares(&demands, available);
        let mut candidates = TopRequests::new(limit);
        for (texture, demands) in demands {
            let info = registry
                .info(texture)
                .ok_or("Missing virtual texture metadata")?;
            let share = shares.get(&texture).copied().unwrap_or(0);
            let (pages, bias) = texture_working_set(texture, info, &demands, share);
            self.coarsened_textures += usize::from(bias > 0);
            self.max_mip_bias = self.max_mip_bias.max(bias);
            for (page, priority) in pages {
                self.visible.push(page);
                candidates.insert(page, !registry.is_resident(page), priority);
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
        assert_eq!(axis_pages(0.98, 1.02, 100, 32, 4), Some(vec![0, 2, 3]));
        assert_eq!(axis_pages(-2., 0., 100, 32, 4), Some(vec![0, 1, 2, 3]));
        assert_eq!(axis_pages(0.4, 0.41, 100, 32, 4), Some(vec![1]));
        assert_eq!(axis_pages(-2., 0., 1 << 20, 4, 16), None);
        assert_eq!(axis_pages(0.01, 0.99, 1 << 20, 4, 16), None);
    }

    #[test]
    fn projected_mip_tracks_principal_axes_and_clamps_to_root() {
        let info = VirtualTextureInfo {
            width: 4096,
            height: 2048,
            tile: 256,
        };
        let gradient = |x: f64, y: f64| UvGradient {
            dx: [x / 4096., 0.],
            dy: [0., y / 2048.],
        };
        let mip = |g| requested_mip(info, Some(&[g]));
        assert_eq!(mip(gradient(1., 1.)), 0);
        assert_eq!(mip(gradient(4., 4.)), 2);
        assert_eq!(mip(gradient(8., 1.)), 1);
        assert_eq!(mip(gradient(16., 1.)), 2);
        assert_eq!(mip(gradient(4096., 2048.)), 4);
        assert_eq!(requested_mip(info, None), 0);
        // A rotated footprint has the same singular values.
        let s = std::f64::consts::FRAC_1_SQRT_2;
        assert_eq!(
            mip(UvGradient {
                dx: [8. * s / 4096., 8. * s / 2048.],
                dy: [-s / 4096., s / 2048.],
            }),
            1
        );
        // Parallel UV gradients are rank one even when both axes vary.
        assert_eq!(
            mip(UvGradient {
                dx: [8. / 4096., 8. / 2048.],
                dy: [0., 0.],
            }),
            1
        );
    }

    #[test]
    fn triangle_gradients_follow_perspective_and_reject_degeneracy() {
        let points = [[0., 0., 1.], [100., 0., 1.], [0., 100., 1.]];
        let uv = [[0., 0.], [1., 0.], [0., 1.]];
        let gradients = triangle_gradients(points, uv).unwrap();
        for g in gradients {
            assert!((g.dx[0] - 0.01).abs() < 1e-9);
            assert!((g.dy[1] - 0.01).abs() < 1e-9);
        }
        let mut perspective = points;
        perspective[1][2] = 0.25;
        let gradients = triangle_gradients(perspective, uv).unwrap();
        assert!(gradients[0].dx[0] < gradients[1].dx[0]);
        assert_ne!(gradients[0].dx, gradients[3].dx);
        assert!(triangle_gradients([points[0], points[1], points[1]], uv).is_none());
    }

    #[test]
    fn virtual_projection_budget_falls_back_without_dropping_instances() {
        use gana_core::{Affine, Material, Mesh, MeshAsset, Texture};
        let mesh = Mesh::new(
            vec![[-0.5, -0.5, 0.], [0.5, -0.5, 0.], [0., 0.5, 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap()
        .with_materials(vec![Material::default()], vec![0])
        .unwrap()
        .with_textures(
            vec![[0., 0.], [1., 0.], [0.5, 1.]],
            vec![Texture::new(1, 1, vec![255; 4]).unwrap()],
            vec![Some(0)],
        )
        .unwrap();
        let mut scene = Scene::default();
        let id = scene
            .add_asset(MeshAsset::new("gradient".into(), mesh).unwrap())
            .unwrap();
        let mut batch = RenderBatch {
            mesh: id,
            material: None,
            mirrored: false,
            instances: vec![crate::RenderInstance {
                object: 1,
                world: Affine::default(),
            }],
        };
        let matrix = std::array::from_fn(|i| if i % 5 == 0 { 1. } else { 0. });
        let gradients = virtual_gradients(
            &scene,
            &[batch.clone(), batch.clone()],
            matrix,
            [800, 600],
            1,
        )
        .unwrap();
        assert_eq!(gradients[&id].as_ref().unwrap().len(), 4);
        batch.instances.push(crate::RenderInstance {
            object: 2,
            world: Affine::default(),
        });
        let gradients = virtual_gradients(&scene, &[batch], matrix, [800, 600], 1).unwrap();
        assert!(gradients[&id].is_none());
        assert_eq!(
            requested_mip(
                VirtualTextureInfo {
                    width: 4096,
                    height: 4096,
                    tile: 256
                },
                None
            ),
            0
        );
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
    fn combined_uv_patches_fit_the_texture_share_with_ancestors() {
        let info = VirtualTextureInfo {
            width: 1024,
            height: 1024,
            tile: 64,
        };
        let demands: Vec<_> = (0..64)
            .map(|i| {
                let u = (i % 8) as f32 / 8.;
                let v = (i / 8) as f32 / 8.;
                TextureDemand {
                    bounds: [[u, v], [u + 0.125, v + 0.125]],
                    mip: 0,
                    pixels: 100.,
                }
            })
            .collect();
        let (pages, bias) = texture_working_set(7, info, &demands, 15);
        assert!(bias > 0);
        assert!(!pages.is_empty());
        assert!(pages.keys().all(|p| p.mip > 0));
        let mut occupied = BTreeSet::new();
        for &page in pages.keys() {
            let mut p = page;
            while p.mip < info.root() {
                occupied.insert(p);
                p = TexturePage {
                    mip: p.mip + 1,
                    x: p.x / 2,
                    y: p.y / 2,
                    ..p
                };
            }
        }
        assert!(occupied.len() <= 15);
        assert!(texture_working_set(7, info, &demands, 0).0.is_empty());
        let (single, bias) = texture_working_set(7, info, &demands[..1], 64);
        assert_eq!(bias, 0);
        assert!(single.keys().all(|p| p.mip == 0));
    }

    #[test]
    fn pinned_root_children_use_their_exact_slot_cost() {
        let info = VirtualTextureInfo {
            width: 1024,
            height: 1024,
            tile: 64,
        };
        let bounds = [[0.; 2], [1.; 2]];
        let (mip, xs, ys) = budgeted_axes(info, bounds, 0, 4);
        assert_eq!(mip + 1, info.root());
        assert_eq!(xs.len() * ys.len(), 4);
        let (pages, bias) = texture_working_set(
            1,
            info,
            &[TextureDemand {
                bounds,
                mip: 0,
                pixels: 100.,
            }],
            4,
        );
        assert_eq!(pages.len(), 4);
        assert_eq!(bias, mip);
        assert!(pages.keys().all(|page| page.mip == mip));
    }

    #[test]
    fn root_only_fallback_reports_actual_bias() {
        let info = VirtualTextureInfo {
            width: 256,
            height: 256,
            tile: 32,
        };
        let demand = TextureDemand {
            bounds: [[0.; 2], [1.; 2]],
            mip: info.root(),
            pixels: 1.,
        };
        assert_eq!(texture_working_set(1, info, &[demand], 0).1, 0);
        assert_eq!(
            texture_working_set(1, info, &[TextureDemand { mip: 0, ..demand }], 0).1,
            info.root()
        );
    }

    #[test]
    fn texture_shares_use_remainder_and_prioritize_visible_coverage() {
        let demand = |pixels| TextureDemand {
            bounds: [[0.; 2], [1.; 2]],
            mip: 0,
            pixels,
        };
        let demands = BTreeMap::from([
            (1, vec![demand(8.)]),
            (2, vec![demand(32.)]),
            (3, vec![demand(16.)]),
        ]);
        assert!(texture_shares(&demands, 0).is_empty());
        assert_eq!(texture_shares(&demands, 3), BTreeMap::from([(2, 3)]));
        assert_eq!(
            texture_shares(&demands, 8),
            BTreeMap::from([(2, 4), (3, 4)])
        );
        assert_eq!(
            texture_shares(&demands, 14),
            BTreeMap::from([(1, 4), (2, 5), (3, 5)])
        );
        let tied = BTreeMap::from([(1, vec![demand(17.)]), (2, vec![demand(31.)])]);
        assert_eq!(texture_shares(&tied, 4), BTreeMap::from([(1, 4)]));
    }

    #[test]
    fn repeated_uv_demands_keep_the_highest_priority() {
        let demand = TextureDemand {
            bounds: [[0.1, 0.2], [0.2, 0.3]],
            mip: 1,
            pixels: 5.,
        };
        let demands = [
            demand,
            TextureDemand {
                pixels: 20.,
                ..demand
            },
            TextureDemand { mip: 2, ..demand },
        ];
        let merged = merge_demands(&demands);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].pixels, 20.);
        assert_eq!(merged[1].mip, 2);
        let info = VirtualTextureInfo {
            width: 256,
            height: 256,
            tile: 32,
        };
        let original = budget_texture_demands(1, info, &demands, 16);
        let deduplicated = texture_working_set(1, info, &merged, 16);
        assert_eq!(original, deduplicated);
    }

    #[test]
    #[ignore = "release benchmark for repeated UV layouts"]
    fn repeated_virtual_demands_benchmark() {
        use std::time::Instant;
        let info = VirtualTextureInfo {
            width: 4096,
            height: 4096,
            tile: 64,
        };
        let demands: Vec<_> = (0..8192)
            .map(|i| {
                let u = (i % 8) as f32 / 8.;
                TextureDemand {
                    bounds: [[u, 0.], [u + 0.125, 0.125]],
                    mip: 0,
                    pixels: (i + 1) as f32,
                }
            })
            .collect();
        let start = Instant::now();
        for _ in 0..20 {
            std::hint::black_box(budget_texture_demands(1, info, &demands, 64));
        }
        let baseline = start.elapsed() / 20;
        let start = Instant::now();
        for _ in 0..20 {
            std::hint::black_box(texture_working_set(1, info, &demands, 64));
        }
        eprintln!(
            "8192 repeated UV demands, 64 slots: raw {baseline:?}, merged {:?} per plan",
            start.elapsed() / 20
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
            .unwrap()
            .with_textures(
                vec![[0., 0.], [1., 0.], [0., 1.]],
                vec![gana_core::Texture::new(1, 1, vec![255; 4]).unwrap()],
                vec![Some(0)],
            )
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
