//! Screen-space geometry for transform handles, in physical viewport pixels.
#[derive(Clone, Copy, Debug)]
pub struct Vertex {
    pub position: [f32; 2],
    pub alpha: f32,
}

/// Build a filled arrow with a narrow transparent edge for diagonal handles.
pub fn arrow(start: [f32; 2], end: [f32; 2]) -> Vec<Vertex> {
    let delta = [end[0] - start[0], end[1] - start[1]];
    let length = delta[0].hypot(delta[1]);
    if !length.is_finite() || length < 5. || !start.iter().all(|v| v.is_finite()) {
        return Vec::new();
    }
    let u = [delta[0] / length, delta[1] / length];
    let n = [-u[1], u[0]];
    let head = (length * 0.35).min(11.);
    let width = (head * 0.43).min(4.5);
    let shaft = width.min(1.65);
    let point = |along: f32, side: f32| {
        [
            start[0] + u[0] * along + n[0] * side,
            start[1] + u[1] * along + n[1] * side,
        ]
    };
    let base = length - head;
    let p = [
        point(0., -shaft),
        point(base, -shaft),
        point(base, -width),
        end,
        point(base, width),
        point(base, shaft),
        point(0., shaft),
    ];
    let solid = |position| Vertex {
        position,
        alpha: 1.,
    };
    let mut out = Vec::with_capacity(51);
    for i in [0, 1, 5, 0, 5, 6, 2, 3, 4] {
        out.push(solid(p[i]));
    }
    // Offset each edge outward and limit the miter at the arrow tip.
    let outer: Vec<_> = (0..p.len())
        .map(|i| {
            let normal = |a: [f32; 2], b: [f32; 2]| {
                let d = [b[0] - a[0], b[1] - a[1]];
                let l = d[0].hypot(d[1]).max(0.0001);
                [d[1] / l, -d[0] / l]
            };
            let a = normal(p[(i + 6) % 7], p[i]);
            let b = normal(p[i], p[(i + 1) % 7]);
            let sum = [a[0] + b[0], a[1] + b[1]];
            let scale = (0.85 / (1. + a[0] * b[0] + a[1] * b[1]).max(0.1)).min(2.5);
            [p[i][0] + sum[0] * scale, p[i][1] + sum[1] * scale]
        })
        .collect();
    for i in 0..p.len() {
        let j = (i + 1) % p.len();
        let a = solid(p[i]);
        let b = solid(p[j]);
        let c = Vertex {
            position: outer[j],
            alpha: 0.,
        };
        let d = Vertex {
            position: outer[i],
            alpha: 0.,
        };
        out.extend([a, b, c, a, c, d]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn handles_are_finite_and_feathered_at_any_angle() {
        assert!(arrow([0., 0.], [0., 0.]).is_empty());
        assert!(arrow([0., 0.], [f32::NAN, 1.]).is_empty());
        for end in [[40., 0.], [0., 40.], [-23., -17.], [5., 0.]] {
            let vertices = arrow([0., 0.], end);
            assert_eq!(vertices.len() % 3, 0);
            assert_eq!(vertices.len(), 51);
            assert!(vertices[..9].iter().all(|v| v.alpha == 1.));
            assert!(vertices
                .iter()
                .all(|v| v.position.iter().all(|x| x.is_finite())));
            assert!(vertices.iter().any(|v| v.alpha == 0.));
            assert!(vertices.iter().any(|v| v.alpha == 1.));
        }
    }
}
