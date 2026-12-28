/// A sparse blend shape delta in mesh bind space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MorphDelta {
    pub vertex: usize,
    pub position: [f32; 3],
    pub normal: [f32; 3],
}

#[derive(Clone, Debug)]
pub struct MorphTarget {
    pub name: String,
    vertex_count: usize,
    deltas: Vec<MorphDelta>,
}

impl MorphTarget {
    pub fn new(
        name: String,
        vertex_count: usize,
        mut deltas: Vec<MorphDelta>,
    ) -> Result<Self, String> {
        if name.is_empty()
            || vertex_count == 0
            || u32::try_from(vertex_count).is_err()
            || deltas.len() > vertex_count
            || deltas.iter().any(|d| {
                d.vertex >= vertex_count
                    || !d.position.iter().chain(&d.normal).all(|v| v.is_finite())
            })
        {
            return Err("Invalid morph target".into());
        }
        deltas.sort_by_key(|d| d.vertex);
        if deltas.windows(2).any(|w| w[0].vertex == w[1].vertex) {
            return Err("Duplicate morph vertex".into());
        }
        Ok(Self {
            name,
            vertex_count,
            deltas,
        })
    }
    pub fn vertex_count(&self) -> usize {
        self.vertex_count
    }
    pub fn deltas(&self) -> &[MorphDelta] {
        &self.deltas
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_sparse_morph_vertices() {
        let d = MorphDelta {
            vertex: 1,
            position: [1., 0., 0.],
            normal: [0.; 3],
        };
        assert!(MorphTarget::new("smile".into(), 2, vec![d]).is_ok());
        assert!(MorphTarget::new("smile".into(), 2, vec![d, d]).is_err());
        assert!(MorphTarget::new("smile".into(), 1, vec![d]).is_err());
    }
}
