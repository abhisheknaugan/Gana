//! Coordinates CPU mip requests and ordered OpenGL uploads.
use crate::{
    GlMipTextureDevice, GlTextureApi, MipUpload, RenderSurface, SurfaceMipStream, SurfaceTextureKey,
};
use gana_core::Mesh;
use std::collections::VecDeque;

/// Owns a matching CPU stream and GPU device. Keep the GL context current
/// until this object is dropped.
pub struct GlSurfaceMipStream {
    stream: SurfaceMipStream,
    device: GlMipTextureDevice,
    pending: VecDeque<MipUpload>,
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

    /// Install up to max_uploads in order. A failed upload remains at the
    /// front of the queue for a later retry.
    pub fn update(&mut self, max_uploads: usize) -> Result<usize, String> {
        let mut count = 0;
        while count < max_uploads {
            if self.pending.is_empty() {
                self.pending.extend(self.stream.update(max_uploads - count));
                if self.pending.is_empty() {
                    break;
                }
            }
            self.device.install(self.pending.front().unwrap())?;
            self.pending.pop_front();
            count += 1;
        }
        Ok(count)
    }

    pub fn pending_uploads(&self) -> usize {
        self.pending.len()
    }
    pub fn gpu_bytes(&self) -> usize {
        self.device.bytes()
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
}
