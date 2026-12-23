//! Instance-buffer consumer contract and a bounded CPU reference device.
use crate::{InstanceBufferKey, PackedInstanceUpdate, INSTANCE_FLOATS};
use std::collections::BTreeMap;

/// Buffer lengths and write offsets are in instances. Data contains
/// INSTANCE_FLOATS values per instance. Resize must preserve the common prefix.
pub trait InstanceBufferDevice {
    fn resize(&mut self, key: InstanceBufferKey, length: usize) -> Result<(), String>;
    fn write(&mut self, key: InstanceBufferKey, start: usize, data: &[f32]) -> Result<(), String>;
    /// Removing an absent buffer must succeed so recovery can be retried.
    fn remove(&mut self, key: InstanceBufferKey) -> Result<(), String>;
}

/// Submit validated packets. Device failures can occur after partial writes.
/// The caller must resynchronize tracked buffers before continuing.
pub fn submit_instance_updates(
    device: &mut impl InstanceBufferDevice,
    updates: &[PackedInstanceUpdate],
) -> Result<(), String> {
    crate::instance_upload::validate_packed_updates(updates)?;
    // Free obsolete resources before allocating replacements.
    for update in updates {
        if let PackedInstanceUpdate::Remove(key) = update {
            device.remove(*key)?;
        }
    }
    for update in updates {
        if let PackedInstanceUpdate::Write {
            key,
            length,
            ranges,
        } = update
        {
            device.resize(*key, *length)?;
            for range in ranges {
                device.write(*key, range.start, &range.data)?;
            }
        }
    }
    Ok(())
}

/// Reference device for headless tests and validation. Budget counts payload
/// bytes, excluding allocator and map overhead.
pub struct CpuInstanceDevice {
    buffers: BTreeMap<InstanceBufferKey, Vec<f32>>,
    max_bytes: usize,
    bytes: usize,
}

impl CpuInstanceDevice {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            buffers: BTreeMap::new(),
            max_bytes,
            bytes: 0,
        }
    }
    pub fn bytes(&self) -> usize {
        self.bytes
    }
    pub fn buffer(&self, key: InstanceBufferKey) -> Option<&[f32]> {
        self.buffers.get(&key).map(Vec::as_slice)
    }
}

impl InstanceBufferDevice for CpuInstanceDevice {
    fn resize(&mut self, key: InstanceBufferKey, length: usize) -> Result<(), String> {
        let floats = length
            .checked_mul(INSTANCE_FLOATS)
            .ok_or("Instance buffer size overflow")?;
        let bytes = floats
            .checked_mul(std::mem::size_of::<f32>())
            .ok_or("Instance buffer size overflow")?;
        let old = self
            .buffers
            .get(&key)
            .map_or(0, |b| b.len() * std::mem::size_of::<f32>());
        let total = (self.bytes - old)
            .checked_add(bytes)
            .filter(|n| *n <= self.max_bytes)
            .ok_or("Instance device budget exceeded")?;
        let buffer = self.buffers.entry(key).or_default();
        buffer
            .try_reserve(floats.saturating_sub(buffer.len()))
            .map_err(|_| "Instance allocation failed")?;
        buffer.resize(floats, 0.);
        self.bytes = total;
        Ok(())
    }

    fn write(&mut self, key: InstanceBufferKey, start: usize, data: &[f32]) -> Result<(), String> {
        if !data.len().is_multiple_of(INSTANCE_FLOATS) || !data.iter().all(|v| v.is_finite()) {
            return Err("Invalid instance data".into());
        }
        let buffer = self
            .buffers
            .get_mut(&key)
            .ok_or("Missing instance buffer")?;
        let begin = start
            .checked_mul(INSTANCE_FLOATS)
            .ok_or("Instance offset overflow")?;
        let end = begin
            .checked_add(data.len())
            .filter(|end| *end <= buffer.len())
            .ok_or("Instance write exceeds buffer")?;
        buffer[begin..end].copy_from_slice(data);
        Ok(())
    }

    fn remove(&mut self, key: InstanceBufferKey) -> Result<(), String> {
        if let Some(buffer) = self.buffers.remove(&key) {
            self.bytes -= std::mem::size_of_val(buffer.as_slice());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn submission_validates_before_touching_device_and_preserves_prefix() {
        use crate::{InstanceDataRange, PackedInstanceUpdate};
        let key = InstanceBufferKey {
            mesh: 1,
            material: None,
            mirrored: false,
            chunk: 0,
        };
        let mut device = CpuInstanceDevice::new(300);
        let write = |length, start, value| PackedInstanceUpdate::Write {
            key,
            length,
            ranges: vec![InstanceDataRange {
                start,
                data: vec![value; INSTANCE_FLOATS],
            }],
        };
        submit_instance_updates(&mut device, &[write(2, 0, 2.)]).unwrap();
        submit_instance_updates(&mut device, &[write(3, 2, 4.)]).unwrap();
        assert_eq!(
            &device.buffer(key).unwrap()[..INSTANCE_FLOATS],
            &[2.; INSTANCE_FLOATS]
        );
        let before = device.buffer(key).unwrap().to_vec();
        assert!(submit_instance_updates(&mut device, &[write(4, 4, 5.)]).is_err());
        assert_eq!(device.buffer(key).unwrap(), before);
    }

    #[test]
    fn cpu_device_preserves_prefix_and_enforces_budget() {
        let key = InstanceBufferKey {
            mesh: 1,
            material: None,
            mirrored: false,
            chunk: 0,
        };
        let mut device = CpuInstanceDevice::new(300);
        device.resize(key, 2).unwrap();
        device.write(key, 1, &[3.; INSTANCE_FLOATS]).unwrap();
        device.resize(key, 3).unwrap();
        assert_eq!(
            &device.buffer(key).unwrap()[INSTANCE_FLOATS..2 * INSTANCE_FLOATS],
            &[3.; INSTANCE_FLOATS]
        );
        assert!(device.resize(key, 4).is_err());
        assert_eq!(device.bytes(), 300);
        assert!(device.write(key, 3, &[1.; INSTANCE_FLOATS]).is_err());
        device.remove(key).unwrap();
        device.remove(key).unwrap();
        assert_eq!(device.bytes(), 0);
    }
}
