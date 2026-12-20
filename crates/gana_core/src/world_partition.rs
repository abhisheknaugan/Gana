use std::collections::{BTreeMap, BTreeSet};

pub const MAX_CELLS_PER_ITEM: u64 = 4096;

/// Horizontal world coordinates. Cells include their lower edge and exclude their upper edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellCoord {
    pub x: i32,
    pub z: i32,
}

/// A closed horizontal bounding box in world units, using doubles for large worlds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartitionBounds {
    pub min: [f64; 2],
    pub max: [f64; 2],
}

impl PartitionBounds {
    pub fn new(min: [f64; 2], max: [f64; 2]) -> Result<Self, String> {
        if !min.iter().chain(&max).all(|v| v.is_finite()) || (0..2).any(|i| min[i] > max[i]) {
            return Err("Invalid world bounds".into());
        }
        Ok(Self { min, max })
    }

    pub fn intersects(self, other: Self) -> bool {
        (0..2).all(|i| self.min[i] <= other.max[i] && other.min[i] <= self.max[i])
    }
}

/// Deterministic spatial index. An item is indexed in every cell touched by its bounds.
#[derive(Clone, Debug, PartialEq)]
pub struct WorldPartition {
    cell_size: f64,
    cells: BTreeMap<CellCoord, BTreeSet<u64>>,
    items: BTreeMap<u64, PartitionBounds>,
}

impl WorldPartition {
    pub fn new(cell_size: f64) -> Result<Self, String> {
        if !cell_size.is_finite() || cell_size <= 0. || cell_size > f64::MAX / 4_294_967_296. {
            return Err("Cell size must be finite and positive".into());
        }
        Ok(Self {
            cell_size,
            cells: BTreeMap::new(),
            items: BTreeMap::new(),
        })
    }

    pub fn cell_size(&self) -> f64 {
        self.cell_size
    }

    pub fn cell_at(&self, point: [f64; 2]) -> Result<CellCoord, String> {
        let mut coord = [0; 2];
        for i in 0..2 {
            let value = (point[i] / self.cell_size).floor();
            if !value.is_finite() || value < i32::MIN as f64 || value > i32::MAX as f64 {
                return Err("World coordinate is outside the partition range".into());
            }
            coord[i] = value as i32;
        }
        Ok(CellCoord {
            x: coord[0],
            z: coord[1],
        })
    }

    pub fn cell_bounds(&self, cell: CellCoord) -> PartitionBounds {
        let min = [
            cell.x as f64 * self.cell_size,
            cell.z as f64 * self.cell_size,
        ];
        PartitionBounds {
            min,
            max: [min[0] + self.cell_size, min[1] + self.cell_size],
        }
    }

    fn span(&self, bounds: PartitionBounds) -> Result<(CellCoord, CellCoord), String> {
        PartitionBounds::new(bounds.min, bounds.max)?;
        Ok((self.cell_at(bounds.min)?, self.cell_at(bounds.max)?))
    }

    fn item_cells(&self, bounds: PartitionBounds) -> Result<Vec<CellCoord>, String> {
        let (min, max) = self.span(bounds)?;
        let width = (i64::from(max.x) - i64::from(min.x) + 1) as u64;
        let depth = (i64::from(max.z) - i64::from(min.z) + 1) as u64;
        if width
            .checked_mul(depth)
            .is_none_or(|n| n > MAX_CELLS_PER_ITEM)
        {
            return Err("Item overlaps too many world cells".into());
        }
        let mut cells = Vec::with_capacity((width * depth) as usize);
        for x in min.x..=max.x {
            for z in min.z..=max.z {
                cells.push(CellCoord { x, z });
            }
        }
        Ok(cells)
    }

    /// Insert or move an item. Invalid updates leave the previous index intact.
    pub fn insert(&mut self, id: u64, bounds: PartitionBounds) -> Result<(), String> {
        if id == 0 {
            return Err("World item ID must be nonzero".into());
        }
        let cells = self.item_cells(bounds)?;
        self.remove(id);
        for cell in cells {
            self.cells.entry(cell).or_default().insert(id);
        }
        self.items.insert(id, bounds);
        Ok(())
    }

    pub fn remove(&mut self, id: u64) -> bool {
        let Some(bounds) = self.items.remove(&id) else {
            return false;
        };
        for cell in self.item_cells(bounds).expect("indexed bounds are valid") {
            if let Some(items) = self.cells.get_mut(&cell) {
                items.remove(&id);
                if items.is_empty() {
                    self.cells.remove(&cell);
                }
            }
        }
        true
    }

    pub fn bounds(&self, id: u64) -> Option<PartitionBounds> {
        self.items.get(&id).copied()
    }

    pub fn occupied_cells(&self) -> impl Iterator<Item = CellCoord> + '_ {
        self.cells.keys().copied()
    }

    /// Return occupied cells in a horizontal search square without scanning the whole world.
    pub fn cells_near(&self, point: [f64; 2], distance: f64) -> Result<Vec<CellCoord>, String> {
        if !point.iter().all(|v| v.is_finite()) || !distance.is_finite() || distance < 0. {
            return Err("Invalid world cell search".into());
        }
        let low = point.map(|v| ((v - distance) / self.cell_size).floor() as i32);
        let high = point.map(|v| ((v + distance) / self.cell_size).floor() as i32);
        Ok(self
            .cells
            .range(
                CellCoord {
                    x: low[0],
                    z: i32::MIN,
                }..=CellCoord {
                    x: high[0],
                    z: i32::MAX,
                },
            )
            .map(|(cell, _)| *cell)
            .filter(|cell| cell.z >= low[1] && cell.z <= high[1])
            .collect())
    }

    /// Return intersecting IDs once each, in ascending order.
    pub fn query(&self, bounds: PartitionBounds) -> Result<Vec<u64>, String> {
        let (min, max) = self.span(bounds)?;
        let mut candidates = BTreeSet::new();
        for (cell, ids) in self.cells.range(
            CellCoord {
                x: min.x,
                z: i32::MIN,
            }..=CellCoord {
                x: max.x,
                z: i32::MAX,
            },
        ) {
            if cell.z >= min.z && cell.z <= max.z {
                candidates.extend(ids);
            }
        }
        Ok(candidates
            .into_iter()
            .filter(|id| self.items[id].intersects(bounds))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(min: [f64; 2], max: [f64; 2]) -> PartitionBounds {
        PartitionBounds::new(min, max).unwrap()
    }

    #[test]
    fn negative_coordinates_and_boundaries_use_floor() {
        let p = WorldPartition::new(10.).unwrap();
        assert_eq!(p.cell_at([-0.1, -10.]).unwrap(), CellCoord { x: -1, z: -1 });
        assert_eq!(p.cell_at([10., 0.]).unwrap(), CellCoord { x: 1, z: 0 });
        assert_eq!(
            p.cell_bounds(CellCoord { x: -1, z: 1 }),
            bounds([-10., 10.], [0., 20.])
        );
        assert!(p.cell_at([f64::NAN, 0.]).is_err());
        assert!(WorldPartition::new(0.).is_err());
    }

    #[test]
    fn nearby_cells_exclude_distant_cells_and_validate_radius() {
        let mut p = WorldPartition::new(10.).unwrap();
        p.insert(1, bounds([-9., -9.], [-8., -8.])).unwrap();
        p.insert(2, bounds([1000., 1000.], [1001., 1001.])).unwrap();
        assert_eq!(
            p.cells_near([0., 0.], 9.).unwrap(),
            vec![CellCoord { x: -1, z: -1 }]
        );
        assert!(p.cells_near([0., 0.], -1.).is_err());
    }

    #[test]
    fn queries_deduplicate_filter_and_move_items_atomically() {
        let mut p = WorldPartition::new(10.).unwrap();
        p.insert(2, bounds([-2., -2.], [12., 12.])).unwrap();
        p.insert(1, bounds([1., 1.], [2., 2.])).unwrap();
        assert_eq!(p.query(bounds([0., 0.], [5., 5.])).unwrap(), vec![1, 2]);
        assert!(p.query(bounds([8., 8.], [9., 9.])).unwrap().contains(&2));
        assert!(p.insert(2, bounds([0., 0.], [1e6, 1e6])).is_err());
        assert!(p.bounds(2).is_some());
        p.insert(2, bounds([100., 100.], [101., 101.])).unwrap();
        assert_eq!(p.query(bounds([0., 0.], [5., 5.])).unwrap(), vec![1]);
        assert!(p.remove(1));
        assert!(!p.remove(1));
        assert_eq!(p.occupied_cells().count(), 1);
    }
}
