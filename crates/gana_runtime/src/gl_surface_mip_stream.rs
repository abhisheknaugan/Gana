//! Coordinates CPU mip requests and ordered OpenGL uploads.
use crate::{
    GlMipTextureDevice, GlTextureApi, MipUpload, RenderBatch, RenderSurface, SurfaceMipStream,
    SurfaceTextureKey, TextureProjection,
};
use gana_core::{Mesh, Scene, Texture, TextureMipSource};
use std::{collections::VecDeque, sync::Arc};

/// Owns a matching CPU stream and GPU device. Keep the GL context current
/// until this object is dropped.
pub struct GlSurfaceMipStream {
    stream: SurfaceMipStream,
    device: GlMipTextureDevice,
    pending: VecDeque<MipUpload>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GlMipUploadStats {
    pub uploads: usize,
    pub bytes: usize,
    pub queued: usize,
    /// Usage-specific texture sources released by the world retention policy.
    /// Direct upload operations leave this at zero.
    pub released_textures: usize,
}

impl GlSurfaceMipStream {
    /// # Safety
    /// The OpenGL API and context must remain valid on this thread through
    /// destruction, with default pixel unpack state.
    pub unsafe fn new(api: GlTextureApi, budget: usize) -> Self {
        Self {
            stream: SurfaceMipStream::new(budget),
            device: unsafe { GlMipTextureDevice::new(api, budget) },
            pending: VecDeque::new(),
        }
    }

    /// Queue missing root mips. Call update before rendering the surface.
    pub fn register(&mut self, mesh: &Mesh, surface: RenderSurface) -> Result<(), String> {
        self.pending.extend(self.stream.register(mesh, surface)?);
        Ok(())
    }

    /// Register material textures through a caller-owned provider resolver.
    pub fn register_with_sources(
        &mut self,
        mesh: &Mesh,
        surface: RenderSurface,
        resolve: impl FnMut(SurfaceTextureKey, &Texture) -> Result<Arc<dyn TextureMipSource>, String>,
    ) -> Result<(), String> {
        self.pending
            .extend(self.stream.register_with_sources(mesh, surface, resolve)?);
        Ok(())
    }

    /// Allow a quarantined source level to be read again.
    pub fn retry_failed_source(&mut self, key: crate::TextureMip) -> bool {
        self.stream.retry_failed(key)
    }

    /// Drain errors from failed source reads. Existing GPU fallbacks remain valid.
    pub fn take_source_errors(&mut self) -> std::collections::BTreeMap<crate::TextureMip, String> {
        self.stream.take_errors()
    }

    pub fn begin_frame(&mut self) {
        self.stream.begin_frame();
    }

    pub fn request(
        &mut self,
        mesh: &Mesh,
        surface: RenderSurface,
        pixels: [f32; 2],
        priority: f32,
    ) -> Result<(), String> {
        self.stream.request(mesh, surface, pixels, priority)
    }

    /// Register and request the materials of visible static batches. The
    /// caller supplies a projection updated from the same batches. A failure
    /// may leave earlier registrations queued for retry or cleanup.
    pub fn prepare_projected(
        &mut self,
        scene: &Scene,
        batches: &[RenderBatch],
        projection: &TextureProjection,
    ) -> Result<(), String> {
        self.prepare_projected_with_sources(scene, batches, projection, |_, image| {
            Ok(Arc::new(image.clone()))
        })
    }

    /// Like prepare_projected, using a resolver for newly encountered textures.
    pub fn prepare_projected_with_sources(
        &mut self,
        scene: &Scene,
        batches: &[RenderBatch],
        projection: &TextureProjection,
        resolve: impl FnMut(SurfaceTextureKey, &Texture) -> Result<Arc<dyn TextureMipSource>, String>,
    ) -> Result<(), String> {
        self.prepare_projected_batches(scene, batches.iter(), projection, resolve)
    }

    /// Prepare textures for both ordered passes using one projection.
    pub fn prepare_ordered_projected(
        &mut self,
        scene: &Scene,
        plan: &crate::RenderPassPlan,
        projection: &TextureProjection,
    ) -> Result<(), String> {
        self.prepare_ordered_projected_with_sources(scene, plan, projection, |_, image| {
            Ok(Arc::new(image.clone()))
        })
    }

    pub fn prepare_ordered_projected_with_sources(
        &mut self,
        scene: &Scene,
        plan: &crate::RenderPassPlan,
        projection: &TextureProjection,
        resolve: impl FnMut(SurfaceTextureKey, &Texture) -> Result<Arc<dyn TextureMipSource>, String>,
    ) -> Result<(), String> {
        self.prepare_projected_batches(scene, plan.batches(), projection, resolve)
    }

    fn prepare_projected_batches<'a>(
        &mut self,
        scene: &Scene,
        batches: impl Iterator<Item = &'a RenderBatch>,
        projection: &TextureProjection,
        mut resolve: impl FnMut(
            SurfaceTextureKey,
            &Texture,
        ) -> Result<Arc<dyn TextureMipSource>, String>,
    ) -> Result<(), String> {
        self.begin_frame();
        let assets: std::collections::BTreeMap<_, _> = scene
            .assets
            .iter()
            .map(|asset| (asset.id, &asset.mesh))
            .collect();
        let mut prepared = std::collections::HashSet::new();
        for batch in batches {
            // A mixed-material mesh can occur in both ordered passes.
            // Its projected mip request is shared unless the override differs.
            let key = (
                batch.mesh,
                batch.material.map(|m| m.all_factors().map(f32::to_bits)),
            );
            if !prepared.insert(key) {
                continue;
            }
            let mesh = assets.get(&batch.mesh).ok_or("Missing projected mesh")?;
            let pixels = projection
                .pixels(batch.mesh)
                .ok_or("Missing texture projection")?;
            let priority = pixels[0] * pixels[1];
            let slots: std::collections::BTreeSet<_> =
                mesh.triangle_materials().iter().copied().collect();
            for slot in slots {
                let surface = crate::resolve_render_surface(mesh, Some(slot), batch.material);
                self.register_with_sources(mesh, surface, &mut resolve)?;
                self.request(mesh, surface, pixels, priority)?;
            }
        }
        Ok(())
    }

    /// Verify that all ordered surfaces can bind after the current uploads.
    /// No GL state is changed. A later upload can make this check succeed.
    pub fn validate_ordered_projected(
        &self,
        scene: &Scene,
        plan: &crate::RenderPassPlan,
        projection: &TextureProjection,
    ) -> Result<(), String> {
        let assets: std::collections::BTreeMap<_, _> = scene
            .assets
            .iter()
            .map(|asset| (asset.id, &asset.mesh))
            .collect();
        let mut checked = std::collections::HashSet::new();
        for batch in plan.batches() {
            let key = (
                batch.mesh,
                batch.material.map(|m| m.all_factors().map(f32::to_bits)),
            );
            if !checked.insert(key) {
                continue;
            }
            let mesh = assets.get(&batch.mesh).ok_or("Missing projected mesh")?;
            let pixels = projection
                .pixels(batch.mesh)
                .ok_or("Missing texture projection")?;
            let slots: std::collections::BTreeSet<_> =
                mesh.triangle_materials().iter().copied().collect();
            for slot in slots {
                let surface = crate::resolve_render_surface(mesh, Some(slot), batch.material);
                let levels = SurfaceMipStream::projected_levels(mesh, surface, pixels)?;
                self.device
                    .validate_surface(&self.stream, mesh, surface, levels)?;
            }
        }
        Ok(())
    }

    /// Install up to max_uploads in order. A failed upload remains at the
    /// front of the queue for a later retry.
    pub fn update(&mut self, max_uploads: usize) -> Result<usize, String> {
        Ok(self.update_budgeted(max_uploads, usize::MAX)?.uploads)
    }

    /// Bound upload count and payload per call. One oversized upload is
    /// allowed when the byte budget is nonzero, preventing permanent stalls.
    pub fn update_budgeted(
        &mut self,
        max_uploads: usize,
        max_bytes: usize,
    ) -> Result<GlMipUploadStats, String> {
        self.update_inner(max_uploads, max_bytes, true)
    }

    /// Upload already queued images without generating additional mips.
    pub fn flush_pending_budgeted(
        &mut self,
        max_uploads: usize,
        max_bytes: usize,
    ) -> Result<GlMipUploadStats, String> {
        self.update_inner(max_uploads, max_bytes, false)
    }

    fn update_inner(
        &mut self,
        max_uploads: usize,
        max_bytes: usize,
        generate: bool,
    ) -> Result<GlMipUploadStats, String> {
        let mut stats = GlMipUploadStats::default();
        if max_bytes == 0 {
            stats.queued = self.pending.len();
            return Ok(stats);
        }
        while stats.uploads < max_uploads {
            if self.pending.is_empty() {
                if !generate {
                    break;
                }
                self.pending.extend(self.stream.update_budgeted(
                    max_uploads - stats.uploads,
                    max_bytes.saturating_sub(stats.bytes),
                ));
                if self.pending.is_empty() {
                    break;
                }
            }
            let size = self.pending.front().unwrap().image.pixels().len();
            if stats.uploads != 0 && size > max_bytes.saturating_sub(stats.bytes) {
                break;
            }
            self.device.install(self.pending.front().unwrap())?;
            self.pending.pop_front();
            stats.uploads += 1;
            stats.bytes = stats.bytes.saturating_add(size);
            if stats.bytes >= max_bytes {
                break;
            }
        }
        stats.queued = self.pending.len();
        Ok(stats)
    }

    pub fn pending_uploads(&self) -> usize {
        self.pending.len()
    }

    /// Exact CPU mip demand for the current frame. GPU uploads may still be
    /// queued even when a level is CPU-resident.
    pub fn demand(&self) -> crate::TextureMipDemand {
        self.stream.demand()
    }
    pub fn gpu_bytes(&self) -> usize {
        self.device.bytes()
    }

    /// Apply a new CPU and GPU residency budget after pending uploads drain.
    pub fn set_budget(&mut self, budget: usize) -> Result<usize, String> {
        if !self.pending.is_empty() || self.device.bytes() != self.stream.resident_bytes() {
            return Err("Drain pending mip uploads before changing the budget".into());
        }
        let evicted = self.stream.set_budget(budget)?;
        for &key in &evicted {
            self.device.remove(key);
        }
        self.device.set_budget(budget)?;
        Ok(evicted.len())
    }

    /// Borrow the matching pair for GlSceneRenderer::render_streamed.
    pub fn bindings(&self) -> (&GlMipTextureDevice, &SurfaceMipStream) {
        (&self.device, &self.stream)
    }

    /// Release a texture after its last reference is gone. Pending uploads
    /// must be drained first so they cannot reinstall a released texture.
    pub fn unregister(&mut self, key: SurfaceTextureKey) -> Result<(), String> {
        if !self.pending.is_empty() {
            return Err("Drain pending mip uploads before unregistering".into());
        }
        for mip in self.stream.unregister(key) {
            self.device.remove(mip);
        }
        Ok(())
    }

    /// Release images outside the complete set of live keys. Drain pending
    /// uploads first. Shared consumers must supply the union of their keys.
    pub fn retain(
        &mut self,
        live: impl IntoIterator<Item = SurfaceTextureKey>,
    ) -> Result<usize, String> {
        if self.pending_uploads() != 0 {
            return Err("Drain pending mip uploads before retaining textures".into());
        }
        let live: std::collections::BTreeSet<_> = live.into_iter().collect();
        let removed: Vec<_> = self
            .stream
            .registered_keys()
            .filter(|key| !live.contains(key))
            .collect();
        for &key in &removed {
            self.unregister(key)?;
        }
        Ok(removed.len())
    }

    /// Retain textures referenced by all scene assets, including offscreen ones.
    pub fn retain_scene(&mut self, scene: &Scene) -> Result<usize, String> {
        let mut live = std::collections::BTreeSet::new();
        for asset in &scene.assets {
            let mesh = &asset.mesh;
            for slot in 0..mesh.materials().len() {
                let surface = crate::resolve_render_surface(mesh, Some(slot as u32), None);
                live.extend(
                    crate::SurfaceTextureSet::resolve(mesh, surface)?
                        .units()
                        .into_iter()
                        .flatten(),
                );
            }
        }
        self.retain(live)
    }

    /// Release textures not used by the complete ordered world plan. Use this
    /// only when this plan includes every consumer of the stream. Shared
    /// consumers should build their union of keys and call `retain` instead.
    pub fn retain_ordered(
        &mut self,
        scene: &Scene,
        plan: &crate::RenderPassPlan,
    ) -> Result<usize, String> {
        let assets: std::collections::BTreeMap<_, _> = scene
            .assets
            .iter()
            .map(|asset| (asset.id, &asset.mesh))
            .collect();
        let mut seen = std::collections::HashSet::new();
        let mut live = std::collections::BTreeSet::new();
        for batch in plan.batches() {
            let key = (
                batch.mesh,
                batch.material.map(|m| m.all_factors().map(f32::to_bits)),
            );
            if !seen.insert(key) {
                continue;
            }
            let mesh = assets.get(&batch.mesh).ok_or("Missing retained mesh")?;
            let slots: std::collections::BTreeSet<_> =
                mesh.triangle_materials().iter().copied().collect();
            for slot in slots {
                let surface = crate::resolve_render_surface(mesh, Some(slot), batch.material);
                live.extend(
                    crate::SurfaceTextureSet::resolve(mesh, surface)?
                        .units()
                        .into_iter()
                        .flatten(),
                );
            }
        }
        self.retain(live)
    }
}
