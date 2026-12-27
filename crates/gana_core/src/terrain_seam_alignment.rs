//! Incremental validation of terrain placement and sample-grid alignment.
use super::super::{grid_from_origin, TilePlacement};
use super::BakeTile;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};

type TileBounds = ([i64; 2], [i64; 2]);

struct Input {
    placement: TilePlacement,
    field: crate::TerrainHeightSnapshot,
}

pub(super) struct AlignmentWork {
    inputs: VecDeque<Input>,
    captured: usize,
    spacing: Option<f32>,
    minimum: [f64; 2],
    staged: Vec<Option<(BakeTile, [f64; 2])>>,
    order: BinaryHeap<Reverse<(u64, usize)>>,
    last_id: Option<u64>,
    tiles: Vec<BakeTile>,
    bounds: Vec<TileBounds>,
    count: usize,
    failed: bool,
}

impl AlignmentWork {
    pub(super) fn new(selected: &[(&crate::SceneObject, &crate::TerrainAsset)]) -> Self {
        let mut work = Self::with_count(selected.len());
        for &(object, asset) in selected {
            work.capture(object, asset)
                .expect("Selection count matches");
        }
        work
    }

    pub(super) fn with_count(count: usize) -> Self {
        Self {
            inputs: VecDeque::with_capacity(count),
            captured: 0,
            spacing: None,
            minimum: [f64::INFINITY; 2],
            staged: Vec::with_capacity(count),
            order: BinaryHeap::with_capacity(count),
            last_id: None,
            tiles: Vec::with_capacity(count),
            bounds: Vec::with_capacity(count),
            count,
            failed: false,
        }
    }

    pub(super) fn remaining_capture(&self) -> usize {
        self.count - self.captured
    }

    pub(super) fn capture(
        &mut self,
        object: &crate::SceneObject,
        asset: &crate::TerrainAsset,
    ) -> Result<(), String> {
        if self.captured == self.count {
            return Err("Terrain seam input capture is complete".into());
        }
        self.inputs.push_back(Input {
            placement: TilePlacement::new(object, asset),
            field: asset.field.height_snapshot(),
        });
        self.captured += 1;
        Ok(())
    }

    pub(super) fn remaining(&self) -> usize {
        self.count - (self.captured - self.inputs.len()) + self.count - self.tiles.len()
    }

    pub(super) fn step(&mut self, budget: usize) -> Result<bool, String> {
        if self.failed {
            return Err("Terrain seam alignment previously failed".into());
        }
        if self.remaining_capture() != 0 {
            return Err("Terrain seam input capture is incomplete".into());
        }
        let result = self.advance(budget);
        self.failed = result.is_err();
        result
    }

    fn advance(&mut self, budget: usize) -> Result<bool, String> {
        for _ in 0..budget.min(self.remaining()) {
            if let Some(input) = self.inputs.pop_front() {
                let id = input.placement.id;
                let dimensions = input.field.dimensions();
                let origin = input.placement.origin(dimensions)?;
                if self.spacing.is_some_and(|s| s != dimensions.2) {
                    return Err("Terrain spacing differs".into());
                }
                self.spacing = Some(dimensions.2);
                for axis in 0..2 {
                    self.minimum[axis] = self.minimum[axis].min(origin[axis]);
                }
                self.order.push(Reverse((id, self.staged.len())));
                self.staged.push(Some((
                    BakeTile {
                        id,
                        field: input.field,
                        grid: [0; 2],
                    },
                    origin,
                )));
            } else {
                // Emit tiles in ascending ID order without a final sort.
                let Reverse((id, index)) = self.order.pop().unwrap();
                if self.last_id == Some(id) {
                    return Err("Duplicate terrain object".into());
                }
                self.last_id = Some(id);
                let (mut tile, origin) = self.staged[index].take().unwrap();
                tile.grid =
                    grid_from_origin(origin, self.minimum, f64::from(self.spacing.unwrap()))?;
                let (width, depth, _) = tile.field.dimensions();
                self.bounds.push((
                    tile.grid,
                    [
                        tile.grid[0] + (width - 1) as i64,
                        tile.grid[1] + (depth - 1) as i64,
                    ],
                ));
                self.tiles.push(tile);
            }
        }
        Ok(self.remaining() == 0)
    }

    pub(super) fn finish(self) -> (Vec<BakeTile>, Vec<TileBounds>) {
        debug_assert!(!self.failed && self.remaining() == 0);
        (self.tiles, self.bounds)
    }
}
