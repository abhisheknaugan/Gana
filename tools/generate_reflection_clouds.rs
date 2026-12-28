//! Regenerate the directional cloud lookup with rustc -O, passing the output path.
const REFLECTION_CLOUD_WIDTH: u32 = 256;
const REFLECTION_CLOUD_HEIGHT: u32 = 128;
fn fract(x: f32) -> f32 {
    x - x.floor()
}
fn hash(p: [f32; 2]) -> f32 {
    let mut q = [
        fract(p[0] * 0.1031),
        fract(p[1] * 0.1030),
        fract(p[0] * 0.0973),
    ];
    let d = q[0] * (q[1] + 33.33) + q[1] * (q[0] + 33.33) + q[2] * (q[2] + 33.33);
    for c in &mut q {
        *c += d;
    }
    fract((q[0] + q[1]) * q[2])
}
fn noise(p: [f32; 2]) -> f32 {
    let i = p.map(f32::floor);
    let f = p.map(|v| {
        let x = fract(v);
        x * x * (3. - 2. * x)
    });
    let mix = |a: f32, b: f32, t: f32| a * (1. - t) + b * t;
    mix(
        mix(hash(i), hash([i[0] + 1., i[1]]), f[0]),
        mix(hash([i[0], i[1] + 1.]), hash([i[0] + 1., i[1] + 1.]), f[0]),
        f[1],
    )
}
fn fbm(mut p: [f32; 2]) -> f32 {
    let (mut value, mut amplitude) = (0., 0.5);
    for _ in 0..5 {
        value += amplitude * noise(p);
        p = [
            (0.8 * p[0] + 0.6 * p[1]) * 2.03 + 13.1,
            (-0.6 * p[0] + 0.8 * p[1]) * 2.03 + 7.7,
        ];
        amplitude *= 0.5;
    }
    value
}
fn field(mut p: [f32; 2]) -> f32 {
    let warp = [
        noise([p[0] * 0.43 + 4.1, p[1] * 0.43 + 8.7]) - 0.5,
        noise([p[0] * 0.43 + 19.2, p[1] * 0.43 + 2.4]) - 0.5,
    ];
    p[0] += warp[0] * 0.85;
    p[1] += warp[1] * 0.85;
    fbm(p.map(|v| v * 0.65)) * 0.78 + fbm([p[0] * 2. + 17.2, p[1] * 2. + 3.4]) * 0.22
}

fn main() {
    let output = std::env::args().nth(1).expect("output path required");
    let mut pixels =
        Vec::with_capacity((REFLECTION_CLOUD_WIDTH * REFLECTION_CLOUD_HEIGHT * 4) as usize);
    for y in 0..REFLECTION_CLOUD_HEIGHT {
        let theta = (y as f32 + 0.5) / REFLECTION_CLOUD_HEIGHT as f32 * std::f32::consts::PI;
        let (sin_theta, cos_theta) = theta.sin_cos();
        for x in 0..REFLECTION_CLOUD_WIDTH {
            let phi =
                ((x as f32 + 0.5) / REFLECTION_CLOUD_WIDTH as f32 - 0.5) * std::f32::consts::TAU;
            let (sin_phi, cos_phi) = phi.sin_cos();
            let value = if cos_theta > 0.015 {
                field([
                    sin_theta * cos_phi / (cos_theta + 0.12) * 2.8,
                    sin_theta * sin_phi / (cos_theta + 0.12) * 2.8,
                ])
            } else {
                0.
            };
            let byte = (value * 255.).round().clamp(0., 255.) as u8;
            pixels.extend_from_slice(&[byte, byte, byte, 255]);
        }
    }
    std::fs::write(output, pixels).expect("write lookup");
}
