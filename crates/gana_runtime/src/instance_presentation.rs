//! Owns upload history together with one instance device.
use crate::{
    pack_instance_updates, submit_instance_updates, InstanceBufferDevice, InstanceUploadTracker,
    RenderBatch,
};

pub struct InstancePresentation<D> {
    device: D,
    uploads: InstanceUploadTracker,
}

impl<D: InstanceBufferDevice> InstancePresentation<D> {
    pub fn new(device: D) -> Self {
        Self {
            device,
            uploads: InstanceUploadTracker::default(),
        }
    }
    pub fn device(&self) -> &D {
        &self.device
    }

    /// Commit history only after all writes succeed. A partial failure forces
    /// complete writes and stale-key removals on the next submission.
    pub fn submit(&mut self, batches: &[RenderBatch]) -> Result<(), String> {
        let (updates, next) = self.uploads.stage(batches);
        let packed = pack_instance_updates(batches, &updates)?;
        if let Err(error) = submit_instance_updates(&mut self.device, &packed) {
            self.uploads.mark_unknown(&next);
            return Err(error);
        }
        self.uploads = next;
        Ok(())
    }

    pub fn invalidate(&mut self) {
        self.uploads.invalidate_device_state();
    }

    /// Remove tracked buffers. Failed removals can be retried.
    pub fn release(&mut self) -> Result<(), String> {
        self.submit(&[])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CpuInstanceDevice, InstanceBufferKey, RenderInstance};
    use gana_core::{Affine, Transform};

    struct Failing {
        cpu: CpuInstanceDevice,
        fail_write: bool,
    }
    impl InstanceBufferDevice for Failing {
        fn resize(&mut self, key: InstanceBufferKey, length: usize) -> Result<(), String> {
            self.cpu.resize(key, length)
        }
        fn write(
            &mut self,
            key: InstanceBufferKey,
            start: usize,
            data: &[f32],
        ) -> Result<(), String> {
            if self.fail_write {
                self.fail_write = false;
                return Err("write failed".into());
            }
            self.cpu.write(key, start, data)
        }
        fn remove(&mut self, key: InstanceBufferKey) -> Result<(), String> {
            self.cpu.remove(key)
        }
    }

    #[test]
    fn partial_failure_rewrites_and_release_removes_buffers() {
        let batches = [RenderBatch {
            mesh: 1,
            material: None,
            mirrored: false,
            instances: vec![RenderInstance {
                object: 1,
                world: Affine::from_transform(&Transform::default()),
            }],
        }];
        let mut p = InstancePresentation::new(Failing {
            cpu: CpuInstanceDevice::new(4096),
            fail_write: true,
        });
        assert!(p.submit(&batches).is_err());
        p.submit(&batches).unwrap();
        let key = InstanceBufferKey {
            mesh: 1,
            material: None,
            mirrored: false,
            chunk: 0,
        };
        assert!(p.device().cpu.buffer(key).unwrap().iter().any(|v| *v != 0.));
        p.release().unwrap();
        assert_eq!(p.device().cpu.bytes(), 0);
    }
}
