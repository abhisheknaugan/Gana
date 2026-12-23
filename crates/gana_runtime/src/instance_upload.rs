//! Backend-neutral instance upload payloads for the OpenGL preview layout.
use crate::{InstanceBufferKey, InstanceBufferUpdate, RenderBatch};
use std::collections::{BTreeMap, BTreeSet};

/// Column-major model matrix followed by the three normal-matrix columns.
/// Each instance occupies 25 f32 values (100 bytes).
pub const INSTANCE_FLOATS: usize = 25;

#[derive(Debug, PartialEq)]
pub struct InstanceDataRange {
    pub start: usize,
    pub data: Vec<f32>,
}

#[derive(Debug, PartialEq)]
pub enum PackedInstanceUpdate {
    Write {
        key: InstanceBufferKey,
        length: usize,
        ranges: Vec<InstanceDataRange>,
    },
    Remove(InstanceBufferKey),
}

/// Pack only the requested ranges. Validate the complete request before
/// returning data so a consumer can reject malformed updates before submission.
pub fn pack_instance_updates(
    batches: &[RenderBatch],
    updates: &[InstanceBufferUpdate],
) -> Result<Vec<PackedInstanceUpdate>, String> {
    let mut lookup = BTreeMap::new();
    let mut chunks = BTreeMap::new();
    for batch in batches {
        let group = (
            batch.mesh,
            batch.material.map(|m| m.all_factors().map(f32::to_bits)),
            batch.mirrored,
        );
        let chunk = chunks.entry(group).or_insert(0);
        let key = InstanceBufferKey {
            mesh: group.0,
            material: group.1,
            mirrored: group.2,
            chunk: *chunk,
        };
        *chunk += 1;
        lookup.insert(key, batch);
    }
    let mut seen = BTreeSet::new();
    let mut result = Vec::with_capacity(updates.len());
    for update in updates {
        let key = match update {
            InstanceBufferUpdate::Write { key, .. } | InstanceBufferUpdate::Remove(key) => *key,
        };
        if !seen.insert(key) {
            return Err("Duplicate instance buffer update".into());
        }
        match update {
            InstanceBufferUpdate::Remove(_) => result.push(PackedInstanceUpdate::Remove(key)),
            InstanceBufferUpdate::Write { length, ranges, .. } => {
                let batch = lookup.get(&key).ok_or("Missing instance batch")?;
                if *length != batch.instances.len() {
                    return Err("Invalid instance buffer length".into());
                }
                let mut end = 0;
                let mut packed = Vec::with_capacity(ranges.len());
                for range in ranges {
                    if range.start < end || range.start >= range.end || range.end > *length {
                        return Err("Invalid instance buffer range".into());
                    }
                    end = range.end;
                    let mut data = Vec::with_capacity(range.len() * INSTANCE_FLOATS);
                    for instance in &batch.instances[range.clone()] {
                        let normal = instance
                            .world
                            .normal_transform()
                            .ok_or("Singular instance transform")?;
                        let model = instance.world.matrix();
                        let normal = normal.basis.into_iter().flatten();
                        data.extend(model.into_iter().chain(normal));
                    }
                    if !data.iter().all(|v| v.is_finite()) {
                        return Err("Nonfinite instance transform".into());
                    }
                    packed.push(InstanceDataRange {
                        start: range.start,
                        data,
                    });
                }
                result.push(PackedInstanceUpdate::Write {
                    key,
                    length: *length,
                    ranges: packed,
                });
            }
        }
    }
    Ok(result)
}

pub(crate) fn validate_packed_updates(updates: &[PackedInstanceUpdate]) -> Result<(), String> {
    let mut keys = BTreeSet::new();
    for update in updates {
        let key = match update {
            PackedInstanceUpdate::Write {
                key,
                length,
                ranges,
            } => {
                let mut end = 0;
                for range in ranges {
                    if range.data.is_empty()
                        || !range.data.len().is_multiple_of(INSTANCE_FLOATS)
                        || range.start < end
                        || !range.data.iter().all(|v| v.is_finite())
                    {
                        return Err("Invalid packed instance range".into());
                    }
                    end = range
                        .start
                        .checked_add(range.data.len() / INSTANCE_FLOATS)
                        .filter(|end| end <= length)
                        .ok_or("Packed instance range exceeds buffer")?;
                }
                *key
            }
            PackedInstanceUpdate::Remove(key) => *key,
        };
        if !keys.insert(key) {
            return Err("Duplicate packed instance key".into());
        }
    }
    Ok(())
}

/// A bounded-per-drain upload queue. Submit each drained packet before
/// draining again. Buffer lengths may be announced on multiple drains.
#[derive(Default)]
pub struct InstanceUploadQueue {
    pending: std::collections::VecDeque<PendingUpload>,
}

enum PendingUpload {
    Write {
        key: InstanceBufferKey,
        length: usize,
        ranges: std::collections::VecDeque<InstanceDataRange>,
        offset: usize,
    },
    Remove(InstanceBufferKey),
}

impl InstanceUploadQueue {
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// Queue one frame. Reject malformed data and overlapping frames.
    pub fn enqueue(&mut self, updates: Vec<PackedInstanceUpdate>) -> Result<(), String> {
        if !self.is_empty() {
            return Err("Instance uploads are still pending".into());
        }
        validate_packed_updates(&updates)?;
        self.pending = updates
            .into_iter()
            .map(|update| match update {
                PackedInstanceUpdate::Write {
                    key,
                    length,
                    ranges,
                } => PendingUpload::Write {
                    key,
                    length,
                    ranges: ranges.into(),
                    offset: 0,
                },
                PackedInstanceUpdate::Remove(key) => PendingUpload::Remove(key),
            })
            .collect();
        Ok(())
    }

    /// Drain whole instances within a byte budget. Removal and length-only
    /// updates do not consume the payload budget.
    pub fn drain_budget(&mut self, max_bytes: usize) -> Result<Vec<PackedInstanceUpdate>, String> {
        let stride = INSTANCE_FLOATS * std::mem::size_of::<f32>();
        if max_bytes < stride {
            return Err("Upload budget must fit one instance".into());
        }
        let mut remaining = max_bytes / stride;
        let mut result = Vec::new();
        while let Some(pending) = self.pending.pop_front() {
            match pending {
                PendingUpload::Remove(key) => result.push(PackedInstanceUpdate::Remove(key)),
                PendingUpload::Write {
                    key,
                    length,
                    mut ranges,
                    mut offset,
                } => {
                    let mut output = Vec::new();
                    while remaining > 0 {
                        let Some(range) = ranges.front() else { break };
                        let available = range.data.len() / INSTANCE_FLOATS - offset;
                        let count = available.min(remaining);
                        let begin = offset * INSTANCE_FLOATS;
                        let end = begin + count * INSTANCE_FLOATS;
                        output.push(InstanceDataRange {
                            start: range.start + offset,
                            data: range.data[begin..end].to_vec(),
                        });
                        remaining -= count;
                        offset += count;
                        if count == available {
                            ranges.pop_front();
                            offset = 0;
                        }
                    }
                    if !output.is_empty() || ranges.is_empty() {
                        result.push(PackedInstanceUpdate::Write {
                            key,
                            length,
                            ranges: output,
                        });
                    }
                    if !ranges.is_empty() {
                        self.pending.push_front(PendingUpload::Write {
                            key,
                            length,
                            ranges,
                            offset,
                        });
                        break;
                    }
                }
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{InstanceUploadTracker, RenderInstance};
    use gana_core::Affine;

    #[test]
    fn upload_queue_splits_whole_instances_and_rejects_overlapping_frames() {
        let key = InstanceBufferKey {
            mesh: 1,
            material: None,
            mirrored: false,
            chunk: 0,
        };
        let write = || PackedInstanceUpdate::Write {
            key,
            length: 5,
            ranges: vec![InstanceDataRange {
                start: 1,
                data: vec![1.; 3 * INSTANCE_FLOATS],
            }],
        };
        let mut queue = InstanceUploadQueue::default();
        queue.enqueue(vec![write()]).unwrap();
        assert!(queue.enqueue(vec![write()]).is_err());
        assert!(queue.drain_budget(99).is_err());
        let first = queue.drain_budget(200).unwrap();
        let PackedInstanceUpdate::Write { ranges, .. } = &first[0] else {
            panic!()
        };
        assert_eq!(
            (ranges[0].start, ranges[0].data.len()),
            (1, 2 * INSTANCE_FLOATS)
        );
        let last = queue.drain_budget(100).unwrap();
        let PackedInstanceUpdate::Write { ranges, .. } = &last[0] else {
            panic!()
        };
        assert_eq!(
            (ranges[0].start, ranges[0].data.len()),
            (3, INSTANCE_FLOATS)
        );
        assert!(queue.is_empty());
        assert!(queue
            .enqueue(vec![PackedInstanceUpdate::Write {
                key,
                length: 1,
                ranges: vec![InstanceDataRange {
                    start: 1,
                    data: vec![0.; INSTANCE_FLOATS]
                }],
            }])
            .is_err());
        assert!(queue.is_empty());
        queue
            .enqueue(vec![PackedInstanceUpdate::Remove(key)])
            .unwrap();
        assert_eq!(
            queue.drain_budget(100).unwrap(),
            vec![PackedInstanceUpdate::Remove(key)]
        );
    }

    #[test]
    fn packs_partial_updates_and_rejects_invalid_ranges() {
        let mut batches = vec![RenderBatch {
            mesh: 1,
            material: None,
            mirrored: false,
            instances: (0..3)
                .map(|object| RenderInstance {
                    object,
                    world: Affine::default(),
                })
                .collect(),
        }];
        let mut tracker = InstanceUploadTracker::default();
        let initial = tracker.update(&batches);
        let packed = pack_instance_updates(&batches, &initial).unwrap();
        let PackedInstanceUpdate::Write { ranges, .. } = &packed[0] else {
            panic!()
        };
        assert_eq!(ranges[0].data.len(), 3 * INSTANCE_FLOATS);
        assert_eq!(&ranges[0].data[..16], &Affine::default().matrix());
        batches[0].instances[1].world.translation[0] = 3.;
        let changed = tracker.update(&batches);
        let packed = pack_instance_updates(&batches, &changed).unwrap();
        let PackedInstanceUpdate::Write { ranges, .. } = &packed[0] else {
            panic!()
        };
        assert_eq!(ranges[0].start, 1);
        assert_eq!(ranges[0].data.len(), INSTANCE_FLOATS);
        let InstanceBufferUpdate::Write { key, .. } = changed[0] else {
            panic!()
        };
        assert!(pack_instance_updates(
            &batches,
            &[InstanceBufferUpdate::Write {
                key,
                length: 3,
                ranges: std::iter::once(2..4).collect(),
            }]
        )
        .is_err());
        batches[0].instances[1].world.basis[0] = [0.; 3];
        assert!(pack_instance_updates(&batches, &changed).is_err());
    }
}
