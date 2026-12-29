use crate::Scene;
use std::{collections::HashSet, mem::size_of, sync::Arc};

/// Approximate owned heap allocations, excluding allocator and container overhead.
#[derive(Default)]
pub(crate) struct HeapEstimate {
    bytes: u64,
    shared: HashSet<usize>,
}

impl HeapEstimate {
    pub(crate) fn add(&mut self, bytes: usize) {
        self.bytes = self.bytes.saturating_add(bytes as u64);
    }

    pub(crate) fn vec<T>(&mut self, values: &Vec<T>) {
        self.add(values.capacity().saturating_mul(size_of::<T>()));
    }

    pub(crate) fn shared(&mut self, address: usize, bytes: usize) -> bool {
        if bytes == 0 || !self.shared.insert(address) {
            return false;
        }
        self.add(bytes);
        true
    }
}

impl crate::MeshAsset {
    /// Estimated decoded heap storage for this asset, excluding GPU and temporary buffers.
    pub fn estimated_heap_bytes(&self) -> u64 {
        let mut heap = HeapEstimate::default();
        heap.add(self.name.capacity());
        if heap.shared(Arc::as_ptr(&self.mesh) as usize, size_of::<crate::Mesh>()) {
            self.mesh.account_heap(&mut heap);
        }
        heap.bytes
    }
}

impl Scene {
    /// Estimate decoded heap bytes. Shared allocations are counted once per scene.
    /// GPU resources, allocator overhead and temporary loading buffers are excluded.
    pub fn estimated_heap_bytes(&self) -> u64 {
        let mut h = HeapEstimate::default();
        h.vec(&self.objects);
        for object in &self.objects {
            h.add(object.name.capacity());
        }
        h.vec(&self.assets);
        for asset in &self.assets {
            h.add(asset.name.capacity());
            if h.shared(Arc::as_ptr(&asset.mesh) as usize, size_of::<crate::Mesh>()) {
                asset.mesh.account_heap(&mut h);
            }
        }
        h.vec(&self.asset_sources);
        for source in &self.asset_sources {
            h.add(source.path.capacity());
        }
        h.vec(&self.prefab_links);
        for link in &self.prefab_links {
            h.add(link.path.capacity());
            h.vec(&link.members);
        }
        h.vec(&self.lod_chains);
        for chain in &self.lod_chains {
            h.vec(&chain.levels);
        }
        h.vec(&self.point_lights);
        h.vec(&self.spot_lights);
        h.vec(&self.terrains);
        for terrain in &self.terrains {
            terrain.field.account_heap(&mut h);
        }
        h.vec(&self.box_colliders);
        h.vec(&self.box_distance_limits);
        h.vec(&self.mesh_ray_colliders);
        h.vec(&self.audio_clips);
        for clip in &self.audio_clips {
            if let Some(stream) = clip.clip.stream_reference() {
                h.add(stream.path.capacity());
            }
            let samples = clip.clip.samples();
            h.shared(samples.as_ptr() as usize, std::mem::size_of_val(samples));
        }
        h.vec(&self.audio_emitters);
        h.vec(&self.audio_zones);
        h.vec(&self.particle_emitters);
        h.vec(&self.vegetation_mesh_bindings);
        if let Some(profile) = &self.vegetation_profile {
            h.add(
                profile
                    .species()
                    .len()
                    .saturating_mul(std::mem::size_of::<crate::VegetationSpecies>()),
            );
        }
        if let Some(catalog) = &self.localization_catalog {
            h.add(catalog.capacity());
        }
        if let Some(timeline) = &self.cinematic_timeline {
            h.add(timeline.capacity());
        }
        if let Some(graph) = &self.visual_graph {
            h.add(graph.capacity());
        }
        if let Some(ui) = &self.visual_ui {
            h.add(ui.capacity());
        }
        h.bytes
    }
}

impl crate::TerrainAsset {
    /// Estimate decoded height, paint and source-layer backing storage across
    /// terrain assets. Shared allocations count once. Meshes, GPU resources,
    /// allocator overhead and temporary decode buffers are excluded.
    pub fn estimated_shared_field_heap_bytes<'a>(
        terrains: impl IntoIterator<Item = &'a Self>,
    ) -> u64 {
        let mut heap = HeapEstimate::default();
        for terrain in terrains {
            terrain.field.account_heap(&mut heap);
        }
        heap.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Mesh, MeshAsset};

    #[test]
    fn terrain_field_estimate_deduplicates_shared_storage() {
        let field = crate::HeightField::flat(17, 17, 1., 0.).unwrap();
        let terrain = crate::TerrainAsset { mesh: 1, field };
        let shared = terrain.clone();
        let single = crate::TerrainAsset::estimated_shared_field_heap_bytes([&terrain]);
        assert_eq!(single, 17 * 17 * 4);
        assert_eq!(
            crate::TerrainAsset::estimated_shared_field_heap_bytes([&terrain, &shared]),
            single
        );
        let separate = crate::TerrainAsset {
            mesh: 2,
            field: crate::HeightField::flat(17, 17, 1., 1.).unwrap(),
        };
        assert_eq!(
            crate::TerrainAsset::estimated_shared_field_heap_bytes([&terrain, &separate]),
            single * 2
        );
    }

    #[test]
    fn terrain_field_estimate_counts_shared_layers_and_copy_on_write_paint() {
        let mut field = crate::HeightField::flat(17, 17, 1., 0.).unwrap();
        field
            .set_layer_texture(1, Some(crate::Texture::new(2, 2, vec![10; 16]).unwrap()))
            .unwrap();
        field.paint([0., 0.], 3., 1., 1).unwrap();
        let first = crate::TerrainAsset { mesh: 1, field };
        let mut second = first.clone();
        let size = crate::TerrainAsset::estimated_shared_field_heap_bytes([&first]);
        assert!(size >= 17 * 17 * 8 + 16);
        assert_eq!(
            crate::TerrainAsset::estimated_shared_field_heap_bytes([&first, &second]),
            size
        );
        second.field.paint([2., 0.], 2., 1., 2).unwrap();
        assert_eq!(
            crate::TerrainAsset::estimated_shared_field_heap_bytes([&first, &second]),
            size + 17 * 17 * 4
        );
    }

    #[test]
    fn shared_mesh_allocations_are_counted_once() {
        let mesh = Mesh::new(vec![[0.; 3]; 1000], vec![[0, 1, 2]]).unwrap();
        let asset = MeshAsset::new("mesh".into(), mesh).unwrap();
        let mut scene = Scene {
            assets: vec![asset.clone()],
            ..Default::default()
        };
        let single = scene.estimated_heap_bytes();
        scene.assets.push(asset);
        let shared = scene.estimated_heap_bytes();
        scene.assets[1].mesh = Arc::new((*scene.assets[1].mesh).clone());
        let cloned = scene.estimated_heap_bytes();
        assert!(shared >= single);
        assert!(shared - single < 1024);
        assert!(cloned - shared < 1024);
        scene.assets[1].mesh = Arc::new(Mesh::new(vec![[0.; 3]; 1000], vec![[0, 1, 2]]).unwrap());
        let separate = scene.estimated_heap_bytes();
        assert!(separate - cloned >= 12_000);
    }
}
