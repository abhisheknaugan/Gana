//! Incremental validation of terrain placement and sample-grid alignment.
use super::super::{grid_from_origin, TilePlacement};
use super::BakeTile;
use std::collections::BTreeSet;

type TileBounds = ([i64; 2], [i64; 2]);

struct Input {
    placement: TilePlacement,
    field: crate::TerrainHeightSnapshot,
}

pub(super) struct AlignmentWork {
    inputs: std::vec::IntoIter<Input>,
    unique: BTreeSet<u64>,
    spacing: Option<f32>,
    minimum: [f64; 2],
    staged: Vec<(BakeTile, [f64; 2])>,
    tiles: Vec<BakeTile>,
    bounds: Vec<TileBounds>,
    count: usize,
    failed: bool,
}

impl AlignmentWork {
    pub(super) fn new(selected: &[(&crate::SceneObject, &crate::TerrainAsset)]) -> Self {
        let inputs: Vec<_> = selected
            .iter()
            .map(|&(object, asset)| Input {
                placement: TilePlacement::new(object, asset),
                field: asset.field.height_snapshot(),
            })
            .collect();
        let count = inputs.len();
        Self {
            inputs: inputs.into_iter(),
            unique: BTreeSet::new(),
            spacing: None,
            minimum: [f64::INFINITY; 2],
            staged: Vec::with_capacity(count),
            tiles: Vec::with_capacity(count),
            bounds: Vec::with_capacity(count),
            count,
            failed: false,
        }
    }

    pub(super) fn remaining(&self) -> usize {
        self.inputs.len() + self.count - self.tiles.len()
    }

    pub(super) fn step(&mut self, budget: usize) -> Result<bool, String> {
        if self.failed {
            return Err("Terrain seam alignment previously failed".into());
        }
        let result = self.advance(budget);
        self.failed = result.is_err();
        result
    }

    fn advance(&mut self, budget: usize) -> Result<bool, String> {
        for _ in 0..budget.min(self.remaining()) {
            if let Some(input) = self.inputs.next() {
                let id = input.placement.id;
                if !self.unique.insert(id) {
                    return Err("Duplicate terrain object".into());
                }
                let dimensions = input.field.dimensions();
                let origin = input.placement.origin(dimensions)?;
                if self.spacing.is_some_and(|s| s != dimensions.2) {
                    return Err("Terrain spacing differs".into());
                }
                self.spacing = Some(dimensions.2);
                for axis in 0..2 {
                    self.minimum[axis] = self.minimum[axis].min(origin[axis]);
                }
                self.staged.push((
                    BakeTile {
                        id,
                        field: input.field,
                        grid: [0; 2],
                    },
                    origin,
                ));
                if self.inputs.len() == 0 {
                    // Pop in ascending object ID order, as in the synchronous path.
                    self.staged
                        .sort_unstable_by_key(|(tile, _)| std::cmp::Reverse(tile.id));
                }
            } else {
                let (mut tile, origin) = self.staged.pop().unwrap();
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
