use crate::{CellCoord, PartitionBounds, WorldPartition};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Cursor, Write};

/// Maps each owning cell to its actual content bounds, including hierarchy overhangs.
#[derive(Clone, Debug, PartialEq)]
pub struct WorldCellCatalog {
    cell_size: f64,
    includes_collider_bounds: bool,
    coverage: BTreeMap<CellCoord, PartitionBounds>,
    index: WorldPartition,
    owners: Vec<CellCoord>,
}

impl WorldCellCatalog {
    pub fn new(
        cell_size: f64,
        coverage: BTreeMap<CellCoord, PartitionBounds>,
    ) -> Result<Self, String> {
        let mut index = WorldPartition::new(cell_size)?;
        let mut owners = Vec::with_capacity(coverage.len());
        for (&cell, &bounds) in &coverage {
            owners.push(cell);
            index.insert(owners.len() as u64, bounds)?;
        }
        Ok(Self {
            cell_size,
            includes_collider_bounds: true,
            coverage,
            index,
            owners,
        })
    }

    /// Version 2 catalogs include authored box collider bounds.
    pub fn includes_collider_bounds(&self) -> bool {
        self.includes_collider_bounds
    }

    pub fn cell_size(&self) -> f64 {
        self.cell_size
    }

    pub fn coverage(&self, cell: CellCoord) -> Option<PartitionBounds> {
        self.coverage.get(&cell).copied()
    }

    pub fn cells(&self) -> impl Iterator<Item = CellCoord> + '_ {
        self.coverage.keys().copied()
    }

    /// Find owner cells whose content bounds intersect a horizontal search square.
    pub fn near(&self, point: [f64; 2], distance: f64) -> Result<Vec<CellCoord>, String> {
        if !point.iter().all(|v| v.is_finite()) || !distance.is_finite() || distance < 0. {
            return Err("Invalid world catalog search".into());
        }
        // An observer must be representable as a world cell, even when its
        // search window extends beyond the edge of the indexed range.
        self.index.cell_at(point)?;
        let bounds =
            PartitionBounds::new(point.map(|v| v - distance), point.map(|v| v + distance))?;
        Ok(self
            .index
            .query(bounds)?
            .into_iter()
            .map(|id| self.owners[id as usize - 1])
            .collect())
    }

    /// Conservative candidates around multiple observers. Observers in the
    /// same world cell share one bounds query. Callers can refine the result
    /// against individual observer distances.
    pub fn candidates_near_observers(
        &self,
        observers: &[[f64; 2]],
        distance: f64,
    ) -> Result<BTreeSet<CellCoord>, String> {
        if observers.is_empty() || !distance.is_finite() || distance < 0. {
            return Err("Invalid world catalog search".into());
        }
        let mut groups = BTreeMap::<CellCoord, ([f64; 2], [f64; 2])>::new();
        for &point in observers {
            let cell = self.index.cell_at(point)?;
            let (min, max) = groups.entry(cell).or_insert((point, point));
            for axis in 0..2 {
                min[axis] = min[axis].min(point[axis]);
                max[axis] = max[axis].max(point[axis]);
            }
        }
        let mut owners = BTreeSet::new();
        for (min, max) in groups.into_values() {
            let bounds =
                PartitionBounds::new(min.map(|v| v - distance), max.map(|v| v + distance))?;
            for id in self.index.query(bounds)? {
                owners.insert(self.owners[id as usize - 1]);
            }
        }
        Ok(owners)
    }

    pub fn encode(&self) -> Result<String, String> {
        let mut bytes = Vec::new();
        self.write_to(&mut bytes).map_err(|e| e.to_string())?;
        String::from_utf8(bytes).map_err(|e| e.to_string())
    }

    /// Write catalog records incrementally to a buffered writer.
    pub fn write_to(&self, mut writer: impl Write) -> std::io::Result<()> {
        let version = if self.includes_collider_bounds { 2 } else { 1 };
        writeln!(
            writer,
            "gana-world-catalog {version}\ncell-size {}",
            self.cell_size
        )?;
        for (cell, b) in &self.coverage {
            writeln!(
                writer,
                "cell {} {} {} {} {} {}",
                cell.x, cell.z, b.min[0], b.min[1], b.max[0], b.max[1]
            )?;
        }
        Ok(())
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        Self::read_from(Cursor::new(text))
    }

    /// Read records incrementally without retaining the serialized document.
    pub fn read_from(reader: impl BufRead) -> Result<Self, String> {
        let mut lines = reader.lines();
        let header = lines.next().transpose().map_err(|e| e.to_string())?;
        let includes_collider_bounds = match header.as_deref() {
            Some("gana-world-catalog 1") => false,
            Some("gana-world-catalog 2") => true,
            _ => return Err("Unsupported world catalog format".into()),
        };
        let size = lines
            .next()
            .transpose()
            .map_err(|e| e.to_string())?
            .as_deref()
            .and_then(|s| s.strip_prefix("cell-size "))
            .and_then(|s| s.parse::<f64>().ok())
            .ok_or("Invalid world cell size")?;
        let mut coverage = BTreeMap::new();
        for line in lines {
            let line = line.map_err(|e| e.to_string())?;
            let parts: Vec<_> = line.split_whitespace().collect();
            let ["cell", x, z, x0, z0, x1, z1] = parts.as_slice() else {
                return Err("Invalid world catalog record".into());
            };
            let cell = CellCoord {
                x: x.parse().map_err(|_| "Invalid cell coordinate")?,
                z: z.parse().map_err(|_| "Invalid cell coordinate")?,
            };
            let number = |s: &str| s.parse::<f64>().map_err(|_| "Invalid world bound");
            let bounds =
                PartitionBounds::new([number(x0)?, number(z0)?], [number(x1)?, number(z1)?])?;
            if coverage.insert(cell, bounds).is_some() {
                return Err("Duplicate world cell".into());
            }
        }
        let mut catalog = Self::new(size, coverage)?;
        catalog.includes_collider_bounds = includes_collider_bounds;
        Ok(catalog)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_catalogs_remain_identifiable_after_round_trip() {
        let text = "gana-world-catalog 1\ncell-size 10\ncell 0 0 0 0 1 1\n";
        let catalog = WorldCellCatalog::decode(text).unwrap();
        assert!(!catalog.includes_collider_bounds());
        assert!(catalog
            .encode()
            .unwrap()
            .starts_with("gana-world-catalog 1"));
        let current = WorldCellCatalog::new(
            10.,
            [(
                CellCoord { x: 0, z: 0 },
                PartitionBounds::new([0., 0.], [1., 1.]).unwrap(),
            )]
            .into(),
        )
        .unwrap();
        assert!(current.includes_collider_bounds());
        assert!(current
            .encode()
            .unwrap()
            .starts_with("gana-world-catalog 2"));
    }

    #[test]
    fn catalog_finds_overhanging_content_and_round_trips() {
        let owner = CellCoord { x: -3, z: 0 };
        let bounds = PartitionBounds::new([-29., 1.], [15., 2.]).unwrap();
        let catalog = WorldCellCatalog::new(10., [(owner, bounds)].into()).unwrap();
        assert_eq!(catalog.near([14., 1.], 1.).unwrap(), vec![owner]);
        assert!(catalog.near([100., 0.], 1.).unwrap().is_empty());
        let text = catalog.encode().unwrap();
        assert_eq!(WorldCellCatalog::decode(&text).unwrap(), catalog);
        assert!(WorldCellCatalog::decode(&(text + "cell -3 0 0 0 1 1\n")).is_err());
    }

    #[test]
    fn grouped_observers_include_every_individual_search() {
        let catalog = WorldCellCatalog::new(
            10.,
            (-5..=5)
                .map(|x| {
                    let p = f64::from(x) * 10.;
                    (
                        CellCoord { x, z: 0 },
                        PartitionBounds::new([p, -1.], [p + 4., 2.]).unwrap(),
                    )
                })
                .collect(),
        )
        .unwrap();
        let observers = [[-11., 1.], [-10.5, 1.5], [1., 1.], [8., 1.], [31., 0.]];
        let candidates = catalog.candidates_near_observers(&observers, 3.).unwrap();
        for observer in observers {
            for cell in catalog.near(observer, 3.).unwrap() {
                assert!(candidates.contains(&cell));
            }
        }
        assert!(catalog.candidates_near_observers(&[], 1.).is_err());
        assert!(catalog
            .candidates_near_observers(&[[f64::NAN, 0.]], 1.)
            .is_err());
        assert!(catalog.candidates_near_observers(&[[0., 0.]], -1.).is_err());
    }

    #[test]
    fn catalog_accepts_large_overhang_without_expanding_every_cell() {
        let owner = CellCoord { x: 0, z: 0 };
        let bounds = PartitionBounds::new([-100000., -100000.], [100000., 100000.]).unwrap();
        let catalog = WorldCellCatalog::new(1., [(owner, bounds)].into()).unwrap();
        assert_eq!(catalog.near([99999., 99999.], 0.).unwrap(), vec![owner]);
        assert_eq!(
            WorldCellCatalog::decode(&catalog.encode().unwrap()).unwrap(),
            catalog
        );
    }
}
