//! Resumable comparison of immutable terrain border normals.
use super::{TerrainChunkCache, TerrainEdgeNormalSet};
use std::cmp::Ordering;
use std::collections::HashSet;
use std::ops::Bound::{Excluded, Unbounded};

pub(super) struct BorderDiff {
    target: TerrainEdgeNormalSet,
    last: Option<[usize; 2]>,
    dirty: HashSet<[usize; 2]>,
    changed: bool,
}

impl TerrainChunkCache {
    /// Compare at most `budget` distinct border coordinates. Returns completion
    /// and the number examined. Existing normals remain active until completion.
    pub fn set_shared_edge_normals_budgeted(
        &mut self,
        target: TerrainEdgeNormalSet,
        budget: usize,
    ) -> Result<(bool, usize), String> {
        if target.dimensions() != [self.grid.width, self.grid.depth] {
            return Err("Terrain border dimensions do not match".into());
        }
        if self.edge_normals.shares_storage(&target) {
            self.border_diff = None;
            return Ok((true, 0));
        }
        if !self.border_diff.as_ref().is_some_and(|diff| {
            diff.target.shares_storage(&target) || (diff.target.is_empty() && target.is_empty())
        }) {
            self.border_diff = Some(BorderDiff {
                target,
                last: None,
                dirty: HashSet::new(),
                changed: false,
            });
        }
        let diff = self.border_diff.as_mut().unwrap();
        let lower = diff.last.map_or(Unbounded, Excluded);
        let mut old = self.edge_normals.range((lower, Unbounded)).peekable();
        let mut new = diff.target.range((lower, Unbounded)).peekable();
        let mut used = 0;
        while used < budget {
            let (point, changed) = match (old.peek(), new.peek()) {
                (Some((a, _)), Some((b, _))) => match a.cmp(b) {
                    Ordering::Less => (*old.next().unwrap().0, true),
                    Ordering::Greater => (*new.next().unwrap().0, true),
                    Ordering::Equal => {
                        let (point, before) = old.next().unwrap();
                        let (_, after) = new.next().unwrap();
                        (*point, before != after)
                    }
                },
                (Some(_), None) => (*old.next().unwrap().0, true),
                (None, Some(_)) => (*new.next().unwrap().0, true),
                (None, None) => break,
            };
            diff.last = Some(point);
            used += 1;
            if changed {
                diff.changed = true;
                let [x, z] = point;
                let cells = self.grid.cells;
                for cx in [x / cells, x.saturating_sub(1) / cells] {
                    for cz in [z / cells, z.saturating_sub(1) / cells] {
                        diff.dirty.insert([cx, cz]);
                    }
                }
            }
        }
        let complete = old.peek().is_none() && new.peek().is_none();
        if complete {
            let diff = self.border_diff.take().unwrap();
            self.pending_dirty.extend(
                diff.dirty
                    .into_iter()
                    .filter(|coord| self.chunks.contains_key(coord)),
            );
            self.edge_normals = diff.target;
            if diff.changed {
                self.last_built.clear();
            }
        }
        Ok((complete, used))
    }
}
