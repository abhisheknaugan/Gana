//! World-space density masks for deterministic vegetation placement.
use std::{collections::VecDeque, fmt::Write, io::Read, path::Path, sync::Arc};

const MAX_SAMPLES: usize = 4_194_304;

#[derive(Clone, Debug, PartialEq)]
struct DensityChange {
    index: usize,
    before: u8,
    after: u8,
}

/// A reversible brush stroke tied to the grid geometry it was created on.
#[derive(Clone, Debug, PartialEq)]
pub struct VegetationDensityEdit {
    origin: [f64; 2],
    spacing: f64,
    dimensions: [usize; 2],
    bounds: [[f64; 2]; 2],
    changes: Vec<DensityChange>,
}

impl VegetationDensityEdit {
    pub fn bounds(&self) -> [[f64; 2]; 2] {
        self.bounds
    }
    pub fn changed_samples(&self) -> usize {
        self.changes.len()
    }

    pub fn undo(&self, map: &mut VegetationDensityMap) -> Result<(), String> {
        self.apply(map, false)
    }
    pub fn redo(&self, map: &mut VegetationDensityMap) -> Result<(), String> {
        self.apply(map, true)
    }
    fn apply(&self, map: &mut VegetationDensityMap, forward: bool) -> Result<(), String> {
        if self.origin != map.origin
            || self.spacing != map.spacing
            || self.dimensions != [map.width, map.depth]
        {
            return Err("Vegetation density grid geometry changed".into());
        }
        if self
            .changes
            .iter()
            .any(|c| map.samples[c.index] != if forward { c.before } else { c.after })
        {
            return Err("Vegetation density edit conflicts with current samples".into());
        }
        if !self.changes.is_empty() {
            let samples = Arc::make_mut(&mut map.samples);
            let mut bounds = [[usize::MAX; 2], [0; 2]];
            for c in &self.changes {
                samples[c.index] = if forward { c.after } else { c.before };
                let point = [c.index % map.width, c.index / map.width];
                for axis in 0..2 {
                    bounds[0][axis] = bounds[0][axis].min(point[axis]);
                    bounds[1][axis] = bounds[1][axis].max(point[axis]);
                }
            }
            map.record_change(bounds);
        }
        Ok(())
    }
}

/// Bounded stroke history. Failed operations leave both the grid and history unchanged.
#[derive(Debug)]
pub struct VegetationDensityHistory {
    undo: std::collections::VecDeque<VegetationDensityEdit>,
    redo: Vec<VegetationDensityEdit>,
    max_strokes: usize,
    max_samples: usize,
    samples: usize,
}

impl VegetationDensityHistory {
    pub fn new(max_strokes: usize, max_samples: usize) -> Result<Self, String> {
        if max_strokes == 0 || max_samples == 0 {
            return Err("Invalid vegetation history limits".into());
        }
        Ok(Self {
            undo: Default::default(),
            redo: Vec::new(),
            max_strokes,
            max_samples,
            samples: 0,
        })
    }

    pub fn paint(
        &mut self,
        map: &mut VegetationDensityMap,
        center: [f64; 2],
        radius: f64,
        target: f64,
        strength: f64,
    ) -> Result<Option<[[f64; 2]; 2]>, String> {
        let Some(edit) = map.paint_edit(center, radius, target, strength)? else {
            return Ok(None);
        };
        if edit.changed_samples() > self.max_samples {
            edit.undo(map)?;
            return Err("Vegetation stroke exceeds history sample budget".into());
        }
        self.samples -= self
            .redo
            .iter()
            .map(VegetationDensityEdit::changed_samples)
            .sum::<usize>();
        self.redo.clear();
        while self.undo.len() >= self.max_strokes
            || self.samples > self.max_samples - edit.changed_samples()
        {
            let old = self
                .undo
                .pop_front()
                .expect("nonempty history exceeds budget");
            self.samples -= old.changed_samples();
        }
        self.samples += edit.changed_samples();
        let bounds = edit.bounds();
        self.undo.push_back(edit);
        Ok(Some(bounds))
    }

    pub fn undo(
        &mut self,
        map: &mut VegetationDensityMap,
    ) -> Result<Option<[[f64; 2]; 2]>, String> {
        let Some(edit) = self.undo.back() else {
            return Ok(None);
        };
        edit.undo(map)?;
        let bounds = edit.bounds();
        self.redo.push(self.undo.pop_back().unwrap());
        Ok(Some(bounds))
    }

    pub fn redo(
        &mut self,
        map: &mut VegetationDensityMap,
    ) -> Result<Option<[[f64; 2]; 2]>, String> {
        let Some(edit) = self.redo.last() else {
            return Ok(None);
        };
        edit.redo(map)?;
        let bounds = edit.bounds();
        self.undo.push_back(self.redo.pop().unwrap());
        Ok(Some(bounds))
    }
}

/// A bounded, bilinearly sampled XZ density grid. Outside the grid density is zero.
#[derive(Clone, Debug)]
pub struct VegetationDensityMap {
    origin: [f64; 2],
    spacing: f64,
    width: usize,
    depth: usize,
    samples: Arc<Vec<u8>>,
    revision: Arc<()>,
    // Bounded ancestry permits local comparisons after several strokes.
    history: VecDeque<(Arc<()>, [[usize; 2]; 2])>,
}

impl PartialEq for VegetationDensityMap {
    fn eq(&self, other: &Self) -> bool {
        self.grid() == other.grid() && self.samples == other.samples
    }
}

impl VegetationDensityMap {
    fn record_change(&mut self, bounds: [[usize; 2]; 2]) {
        self.history.push_back((self.revision.clone(), bounds));
        if self.history.len() > 32 {
            self.history.pop_front();
        }
        self.revision = Arc::new(());
    }

    fn changes_since(&self, older: &Self) -> Option<[[usize; 2]; 2]> {
        let start = self
            .history
            .iter()
            .position(|(id, _)| Arc::ptr_eq(id, &older.revision))?;
        let mut bounds = self.history[start].1;
        for (_, next) in self.history.iter().skip(start + 1) {
            for axis in 0..2 {
                bounds[0][axis] = bounds[0][axis].min(next[0][axis]);
                bounds[1][axis] = bounds[1][axis].max(next[1][axis]);
            }
        }
        Some(bounds)
    }
    pub fn grid(&self) -> ([f64; 2], f64, [usize; 2]) {
        (self.origin, self.spacing, [self.width, self.depth])
    }

    pub fn bounds(&self) -> [[f64; 2]; 2] {
        [
            self.origin,
            [
                self.origin[0] + (self.width - 1) as f64 * self.spacing,
                self.origin[1] + (self.depth - 1) as f64 * self.spacing,
            ],
        ]
    }

    /// Extend the grid on its existing sample lattice, filling new space at full density.
    pub fn expanded_to_include(&self, min: [f64; 2], max: [f64; 2]) -> Result<Self, String> {
        if (0..2).any(|a| !min[a].is_finite() || !max[a].is_finite() || min[a] > max[a]) {
            return Err("Invalid vegetation density bounds".into());
        }
        let dims = [self.width, self.depth];
        let mut start = [0usize; 2];
        let mut size = [0usize; 2];
        let mut origin = self.origin;
        for a in 0..2 {
            let lo = ((min[a] - self.origin[a]) / self.spacing).floor().min(0.);
            let hi = ((max[a] - self.origin[a]) / self.spacing)
                .ceil()
                .max((dims[a] - 1) as f64);
            if !lo.is_finite() || !hi.is_finite() || hi - lo >= MAX_SAMPLES as f64 {
                return Err("Vegetation density grid exceeds sample limit".into());
            }
            start[a] = (-lo) as usize;
            size[a] = (hi - lo) as usize + 1;
            origin[a] += lo * self.spacing;
        }
        let count = size[0]
            .checked_mul(size[1])
            .filter(|&n| n <= MAX_SAMPLES)
            .ok_or("Vegetation density grid exceeds sample limit")?;
        let mut samples = vec![255; count];
        for z in 0..self.depth {
            let offset = (z + start[1]) * size[0] + start[0];
            samples[offset..offset + self.width]
                .copy_from_slice(&self.samples[z * self.width..(z + 1) * self.width]);
        }
        Self::new(origin, self.spacing, size[0], size[1], samples)
    }

    /// Bounds of changed samples, expanded to cover bilinear interpolation.
    /// A changed grid geometry requires invalidating both complete grids.
    pub fn changed_bounds(&self, other: &Self) -> Result<Option<[[f64; 2]; 2]>, String> {
        if self.grid() != other.grid() {
            return Err("Vegetation density grid geometry changed".into());
        }
        if Arc::ptr_eq(&self.revision, &other.revision) {
            return Ok(None);
        }
        let region = self
            .changes_since(other)
            .or_else(|| other.changes_since(self))
            .unwrap_or([[0, 0], [self.width - 1, self.depth - 1]]);
        let mut bounds: Option<[[usize; 2]; 2]> = None;
        for z in region[0][1]..=region[1][1] {
            for x in region[0][0]..=region[1][0] {
                let i = z * self.width + x;
                if self.samples[i] == other.samples[i] {
                    continue;
                }
                let b = bounds.get_or_insert([[x, z], [x, z]]);
                b[0][0] = b[0][0].min(x);
                b[0][1] = b[0][1].min(z);
                b[1][0] = b[1][0].max(x);
                b[1][1] = b[1][1].max(z);
            }
        }
        Ok(bounds.map(|b| {
            [
                [
                    self.origin[0] + b[0][0].saturating_sub(1) as f64 * self.spacing,
                    self.origin[1] + b[0][1].saturating_sub(1) as f64 * self.spacing,
                ],
                [
                    self.origin[0] + (b[1][0] + 1).min(self.width - 1) as f64 * self.spacing,
                    self.origin[1] + (b[1][1] + 1).min(self.depth - 1) as f64 * self.spacing,
                ],
            ]
        }))
    }

    /// Scene masks leave terrain outside the authored grid at full density.
    pub fn scene_sample(&self, point: [f64; 2]) -> f64 {
        if (0..2).any(|axis| {
            point[axis] < self.origin[axis]
                || point[axis]
                    > self.origin[axis] + ([self.width, self.depth][axis] - 1) as f64 * self.spacing
        }) {
            return 1.;
        }
        self.sample(point).unwrap_or(0.)
    }

    pub fn new(
        origin: [f64; 2],
        spacing: f64,
        width: usize,
        depth: usize,
        samples: Vec<u8>,
    ) -> Result<Self, String> {
        if !origin.iter().all(|v| v.is_finite())
            || !spacing.is_finite()
            || spacing <= 0.
            || width < 2
            || depth < 2
            || width
                .checked_mul(depth)
                .is_none_or(|n| n > MAX_SAMPLES || n != samples.len())
            || !(origin[0] + (width - 1) as f64 * spacing).is_finite()
            || !(origin[1] + (depth - 1) as f64 * spacing).is_finite()
        {
            return Err("Invalid vegetation density grid".into());
        }
        Ok(Self {
            origin,
            spacing,
            width,
            depth,
            samples: Arc::new(samples),
            revision: Arc::new(()),
            history: VecDeque::new(),
        })
    }

    pub fn sample(&self, point: [f64; 2]) -> Result<f64, String> {
        if !point.iter().all(|v| v.is_finite()) {
            return Err("Invalid vegetation density position".into());
        }
        let x = (point[0] - self.origin[0]) / self.spacing;
        let z = (point[1] - self.origin[1]) / self.spacing;
        if !(0. ..=(self.width - 1) as f64).contains(&x)
            || !(0. ..=(self.depth - 1) as f64).contains(&z)
        {
            return Ok(0.);
        }
        let ix = (x.floor() as usize).min(self.width - 2);
        let iz = (z.floor() as usize).min(self.depth - 2);
        let (tx, tz) = (x - ix as f64, z - iz as f64);
        let value = |a, b| f64::from(self.samples[b * self.width + a]) / 255.;
        let a = value(ix, iz) * (1. - tx) + value(ix + 1, iz) * tx;
        let b = value(ix, iz + 1) * (1. - tx) + value(ix + 1, iz + 1) * tx;
        Ok(a * (1. - tz) + b * tz)
    }

    /// Blend samples inside a circular brush. Return world bounds expanded
    /// by one grid cell to cover all affected interpolation neighborhoods.
    pub fn paint(
        &mut self,
        center: [f64; 2],
        radius: f64,
        target: f64,
        strength: f64,
    ) -> Result<Option<[[f64; 2]; 2]>, String> {
        Ok(self
            .paint_edit(center, radius, target, strength)?
            .map(|edit| edit.bounds()))
    }

    /// Paint and retain a sparse reversible record of changed samples.
    pub fn paint_edit(
        &mut self,
        center: [f64; 2],
        radius: f64,
        target: f64,
        strength: f64,
    ) -> Result<Option<VegetationDensityEdit>, String> {
        if !center.iter().all(|v| v.is_finite())
            || !radius.is_finite()
            || radius <= 0.
            || !(0. ..=1.).contains(&target)
            || !(0. ..=1.).contains(&strength)
        {
            return Err("Invalid vegetation density brush".into());
        }
        let mut bounds: Option<[[usize; 2]; 2]> = None;
        let mut changes = Vec::new();
        let range = |axis: usize, count: usize| {
            let lo = ((center[axis] - radius - self.origin[axis]) / self.spacing)
                .floor()
                .clamp(0., (count - 1) as f64) as usize;
            let hi = ((center[axis] + radius - self.origin[axis]) / self.spacing)
                .ceil()
                .clamp(0., (count - 1) as f64) as usize;
            lo..=hi
        };
        let xs = range(0, self.width);
        let zs = range(1, self.depth);
        for z in zs {
            for x in xs.clone() {
                let dx = self.origin[0] + x as f64 * self.spacing - center[0];
                let dz = self.origin[1] + z as f64 * self.spacing - center[1];
                let distance = dx.hypot(dz);
                if distance >= radius {
                    continue;
                }
                let t = 1. - distance / radius;
                let alpha = t * t * (3. - 2. * t) * strength;
                let index = z * self.width + x;
                let old = self.samples[index];
                let new = (f64::from(old) + (target * 255. - f64::from(old)) * alpha).round() as u8;
                if old == new {
                    continue;
                }
                Arc::make_mut(&mut self.samples)[index] = new;
                changes.push(DensityChange {
                    index,
                    before: old,
                    after: new,
                });
                let b = bounds.get_or_insert([[x, z], [x, z]]);
                b[0][0] = b[0][0].min(x);
                b[0][1] = b[0][1].min(z);
                b[1][0] = b[1][0].max(x);
                b[1][1] = b[1][1].max(z);
            }
        }
        if let Some(bounds) = bounds {
            self.record_change(bounds);
        }
        Ok(bounds.map(|b| {
            let bounds = [
                [
                    self.origin[0] + b[0][0].saturating_sub(1) as f64 * self.spacing,
                    self.origin[1] + b[0][1].saturating_sub(1) as f64 * self.spacing,
                ],
                [
                    self.origin[0] + (b[1][0] + 1).min(self.width - 1) as f64 * self.spacing,
                    self.origin[1] + (b[1][1] + 1).min(self.depth - 1) as f64 * self.spacing,
                ],
            ];
            VegetationDensityEdit {
                origin: self.origin,
                spacing: self.spacing,
                dimensions: [self.width, self.depth],
                bounds,
                changes,
            }
        }))
    }

    /// Versioned text format with two hex digits per sample.
    pub fn encode(&self) -> Result<String, String> {
        let mut text = format!(
            "gana-vegetation-density 1\ngrid {} {} {} {} {}\n",
            self.origin[0], self.origin[1], self.spacing, self.width, self.depth
        );
        for row in self.samples.chunks(self.width) {
            for value in row {
                write!(&mut text, "{value:02x}").map_err(|e| e.to_string())?;
            }
            text.push('\n');
        }
        Ok(text)
    }

    /// Export an 8-bit binary PGM. World coordinates are supplied separately on import.
    pub fn encode_pgm(&self) -> Vec<u8> {
        let mut bytes = format!("P5\n{} {}\n255\n", self.width, self.depth).into_bytes();
        bytes.extend_from_slice(self.samples.as_slice());
        bytes
    }

    /// Import a binary PGM with 8-bit or 16-bit samples into the requested world grid.
    pub fn decode_pgm(bytes: &[u8], origin: [f64; 2], spacing: f64) -> Result<Self, String> {
        let invalid = || "Invalid binary PGM vegetation mask".to_string();
        let mut pos = 0;
        let mut tokens = Vec::new();
        while tokens.len() < 4 {
            while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
                pos += 1;
            }
            if pos >= bytes.len() || pos > 4096 {
                return Err(invalid());
            }
            if bytes[pos] == b'#' {
                while pos < bytes.len() && bytes[pos] != b'\n' && pos <= 4096 {
                    pos += 1;
                }
                continue;
            }
            let start = pos;
            while pos < bytes.len()
                && !bytes[pos].is_ascii_whitespace()
                && bytes[pos] != b'#'
                && pos <= 4096
            {
                pos += 1;
            }
            if start == pos || pos > 4096 {
                return Err(invalid());
            }
            tokens.push(std::str::from_utf8(&bytes[start..pos]).map_err(|_| invalid())?);
        }
        if tokens[0] != "P5" || pos >= bytes.len() || !bytes[pos].is_ascii_whitespace() {
            return Err(invalid());
        }
        if bytes[pos] == b'\r' && bytes.get(pos + 1) == Some(&b'\n') {
            pos += 1;
        }
        pos += 1;
        let width: usize = tokens[1].parse().map_err(|_| invalid())?;
        let depth: usize = tokens[2].parse().map_err(|_| invalid())?;
        let max: u32 = tokens[3].parse().map_err(|_| invalid())?;
        let count = width
            .checked_mul(depth)
            .filter(|n| *n <= MAX_SAMPLES)
            .ok_or_else(invalid)?;
        if width < 2 || depth < 2 || !(1..=65535).contains(&max) {
            return Err(invalid());
        }
        let stride = if max < 256 { 1 } else { 2 };
        if bytes.len() - pos != count * stride {
            return Err(invalid());
        }
        let mut samples = Vec::with_capacity(count);
        for sample in bytes[pos..].chunks_exact(stride) {
            let value = if stride == 1 {
                u32::from(sample[0])
            } else {
                u32::from(u16::from_be_bytes([sample[0], sample[1]]))
            };
            if value > max {
                return Err(invalid());
            }
            samples.push(((value * 255 + max / 2) / max) as u8);
        }
        Self::new(origin, spacing, width, depth, samples)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        crate::scene_io::save_text(path, &self.encode()?)
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut text = String::new();
        file.take((MAX_SAMPLES * 3 + 257) as u64)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        Self::decode(&text)
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        if text.len() > MAX_SAMPLES * 3 + 256 {
            return Err("Vegetation density document is too large".into());
        }
        let invalid = || "Invalid vegetation density document".to_string();
        let mut lines = text.lines();
        if lines.next() != Some("gana-vegetation-density 1") {
            return Err(invalid());
        }
        let fields: Vec<_> = lines
            .next()
            .ok_or_else(invalid)?
            .split_whitespace()
            .collect();
        let ["grid", ox, oz, spacing, width, depth] = fields.as_slice() else {
            return Err(invalid());
        };
        let origin = [
            ox.parse().map_err(|_| invalid())?,
            oz.parse().map_err(|_| invalid())?,
        ];
        let spacing = spacing.parse().map_err(|_| invalid())?;
        let width: usize = width.parse().map_err(|_| invalid())?;
        let depth: usize = depth.parse().map_err(|_| invalid())?;
        let count = width
            .checked_mul(depth)
            .filter(|n| *n <= MAX_SAMPLES)
            .ok_or_else(invalid)?;
        if width < 2 || depth < 2 {
            return Err(invalid());
        }
        let mut samples = Vec::with_capacity(count);
        for _ in 0..depth {
            let row = lines.next().ok_or_else(invalid)?;
            if row.len() != width * 2 || !row.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(invalid());
            }
            for pair in row.as_bytes().as_chunks::<2>().0 {
                samples.push(
                    u8::from_str_radix(std::str::from_utf8(pair).map_err(|_| invalid())?, 16)
                        .map_err(|_| invalid())?,
                );
            }
        }
        if lines.next().is_some() {
            return Err(invalid());
        }
        Self::new(origin, spacing, width, depth, samples)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_comparisons_match_full_scan_across_history_and_branches() {
        let original =
            VegetationDensityMap::new([0.; 2], 1., 128, 128, vec![255; 128 * 128]).unwrap();
        let mut edited = original.clone();
        let stroke = edited.paint_edit([20., 30.], 5., 0., 1.).unwrap().unwrap();
        let branch = edited.clone();
        edited.paint([90., 85.], 3., 0., 1.).unwrap();
        let full = |map: &VegetationDensityMap| {
            VegetationDensityMap::new(
                map.origin,
                map.spacing,
                map.width,
                map.depth,
                map.samples.as_ref().clone(),
            )
            .unwrap()
        };
        for (a, b) in [
            (&original, &edited),
            (&edited, &original),
            (&branch, &edited),
        ] {
            assert_eq!(a.changed_bounds(b), full(a).changed_bounds(&full(b)));
        }
        stroke.undo(&mut edited).unwrap();
        assert_eq!(
            original.changed_bounds(&edited),
            full(&original).changed_bounds(&full(&edited))
        );
        stroke.redo(&mut edited).unwrap();
        let mut sibling = original.clone();
        sibling.paint([70., 70.], 4., 0., 1.).unwrap();
        assert_eq!(
            sibling.changed_bounds(&edited),
            full(&sibling).changed_bounds(&full(&edited))
        );
        for i in 0..40 {
            edited.paint([i as f64 + 1., 110.], 2., 0., 1.).unwrap();
        }
        assert_eq!(
            original.changed_bounds(&edited),
            full(&original).changed_bounds(&full(&edited))
        );
        assert_eq!(edited.changed_bounds(&edited.clone()).unwrap(), None);
    }

    #[test]
    #[ignore = "release-mode vegetation comparison benchmark"]
    fn density_local_comparison_benchmark() {
        use std::{hint::black_box, time::Instant};
        let original =
            VegetationDensityMap::new([0.; 2], 1., 2048, 2048, vec![255; 2048 * 2048]).unwrap();
        let mut edited = original.clone();
        edited.paint([1024., 1024.], 8., 0., 1.).unwrap();
        let unrelated =
            VegetationDensityMap::new([0.; 2], 1., 2048, 2048, edited.samples.as_ref().clone())
                .unwrap();
        for (name, map) in [("local", &edited), ("full", &unrelated)] {
            let start = Instant::now();
            for _ in 0..20 {
                black_box(original.changed_bounds(black_box(map)).unwrap());
            }
            eprintln!("{name}: {:?}", start.elapsed());
        }
        assert_eq!(
            original.changed_bounds(&edited),
            original.changed_bounds(&unrelated)
        );
    }

    #[test]
    fn expansion_preserves_samples_and_invalidates_interpolation_bounds() {
        let map = VegetationDensityMap::new([0., 0.], 1., 2, 2, vec![0, 255, 255, 255]).unwrap();
        let expanded = map.expanded_to_include([-2., -1.], [3., 2.]).unwrap();
        assert_eq!(expanded.grid(), ([-2., -1.], 1., [6, 4]));
        assert_eq!(expanded.sample([0., 0.]).unwrap(), 0.);
        assert_eq!(expanded.scene_sample([-10., 0.]), 1.);
        assert!(map.changed_bounds(&expanded).is_err());
        let mut painted = map.clone();
        painted.paint([1., 1.], 1., 0., 1.).unwrap();
        assert_eq!(
            map.changed_bounds(&painted).unwrap(),
            Some([[0., 0.], [1., 1.]])
        );
        assert!(map.expanded_to_include([-1e20, 0.], [0., 0.]).is_err());
    }

    #[test]
    fn samples_and_round_trips_density() {
        let map = VegetationDensityMap::new([-1., -1.], 2., 2, 2, vec![0, 255, 255, 0]).unwrap();
        assert_eq!(map.sample([0., 0.]).unwrap(), 0.5);
        assert_eq!(map.sample([1., -1.]).unwrap(), 1.);
        assert_eq!(map.sample([2., 0.]).unwrap(), 0.);
        assert!(map.sample([f64::NAN, 0.]).is_err());
        let text = map.encode().unwrap();
        assert_eq!(VegetationDensityMap::decode(&text).unwrap(), map);
        assert!(VegetationDensityMap::decode(&(text + "bad\n")).is_err());
        assert!(VegetationDensityMap::decode(
            "gana-vegetation-density 1\ngrid 0 0 1 999999999 999999999\n"
        )
        .is_err());
    }

    #[test]
    fn pgm_masks_round_trip_and_validate_binary_samples() {
        let map = VegetationDensityMap::new([-2., 3.], 2., 2, 2, vec![10, 32, 0, 255]).unwrap();
        assert_eq!(
            VegetationDensityMap::decode_pgm(&map.encode_pgm(), [-2., 3.], 2.).unwrap(),
            map
        );
        let mut wide = b"P5\n# mask\n2 2\n65535\n".to_vec();
        wide.extend_from_slice(&[0, 0, 128, 0, 255, 255, 0, 10]);
        let decoded = VegetationDensityMap::decode_pgm(&wide, [0., 0.], 1.).unwrap();
        assert_eq!(decoded.samples.as_slice(), &[0, 128, 255, 0]);
        wide.pop();
        assert!(VegetationDensityMap::decode_pgm(&wide, [0., 0.], 1.).is_err());
        assert!(VegetationDensityMap::decode_pgm(b"P5\n999999999 2\n255\n", [0., 0.], 1.).is_err());
    }

    #[test]
    fn bounded_history_branches_and_preserves_conflicts() {
        let mut map = VegetationDensityMap::new([-2., -2.], 1., 5, 5, vec![0; 25]).unwrap();
        let mut history = VegetationDensityHistory::new(2, 4).unwrap();
        history.paint(&mut map, [0., 0.], 0.9, 1., 1.).unwrap();
        history.paint(&mut map, [1., 0.], 0.9, 1., 1.).unwrap();
        history.undo(&mut map).unwrap().unwrap();
        history.redo(&mut map).unwrap().unwrap();
        history.undo(&mut map).unwrap().unwrap();
        history.paint(&mut map, [-1., 0.], 0.9, 1., 1.).unwrap();
        assert!(history.redo(&mut map).unwrap().is_none());
        let snapshot = map.clone();
        assert!(history.paint(&mut map, [0., 0.], 10., 1., 1.).is_err());
        assert_eq!(map, snapshot);
        map.paint([-1., 0.], 0.9, 0., 1.).unwrap();
        assert!(history.undo(&mut map).is_err());
        assert!(history.undo(&mut map).is_err());
    }

    #[test]
    fn sparse_strokes_undo_redo_and_reject_conflicts_atomically() {
        let mut map = VegetationDensityMap::new([-2., -2.], 1., 5, 5, vec![0; 25]).unwrap();
        let initial = map.clone();
        let edit = map.paint_edit([0., 0.], 1.5, 1., 1.).unwrap().unwrap();
        let painted = map.clone();
        assert!(edit.changed_samples() > 1);
        edit.undo(&mut map).unwrap();
        assert_eq!(map, initial);
        edit.redo(&mut map).unwrap();
        assert_eq!(map, painted);
        let mut conflicting = painted.clone();
        conflicting.paint([0., 0.], 0.9, 0., 1.).unwrap();
        let snapshot = conflicting.clone();
        assert!(edit.undo(&mut conflicting).is_err());
        assert_eq!(conflicting, snapshot);
        let mut different = VegetationDensityMap::new([0., 0.], 1., 5, 5, vec![0; 25]).unwrap();
        assert!(edit.redo(&mut different).is_err());
    }

    #[test]
    fn painting_reports_interpolation_bounds_and_rejects_invalid_inputs() {
        let mut map = VegetationDensityMap::new([-2., -2.], 1., 5, 5, vec![0; 25]).unwrap();
        let original = map.clone();
        assert!(map.paint([0., 0.], 1., f64::NAN, 1.).is_err());
        assert_eq!(map, original);
        assert_eq!(
            map.paint([0., 0.], 0.9, 1., 1.).unwrap(),
            Some([[-1., -1.], [1., 1.]])
        );
        assert_eq!(map.sample([0., 0.]).unwrap(), 1.);
        assert_eq!(map.sample([0.5, 0.]).unwrap(), 0.5);
        assert!(map.paint([100., 100.], 1., 1., 1.).unwrap().is_none());
    }
}
