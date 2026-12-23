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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{InstanceUploadTracker, RenderInstance};
    use gana_core::Affine;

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
