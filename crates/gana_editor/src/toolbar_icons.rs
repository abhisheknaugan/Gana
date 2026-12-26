use crate::native::*;
use std::cell::RefCell;

type Point = (f32, f32);
type Segment = (Point, Point);

fn pixels(index: usize) -> Vec<u8> {
    let segments = RefCell::new(Vec::<Segment>::new());
    let path = |points: &[Point]| {
        for pair in points.windows(2) {
            segments.borrow_mut().push((pair[0], pair[1]));
        }
    };
    let circle = |cx: f32, cy: f32, radius: f32| {
        for i in 0..32 {
            let a = i as f32 * std::f32::consts::TAU / 32.;
            let b = (i + 1) as f32 * std::f32::consts::TAU / 32.;
            path(&[
                (cx + radius * a.cos(), cy + radius * a.sin()),
                (cx + radius * b.cos(), cy + radius * b.sin()),
            ]);
        }
    };
    match index {
        0 => {
            path(&[
                (3., 1.),
                (10., 1.),
                (14., 5.),
                (14., 15.),
                (3., 15.),
                (3., 1.),
            ]);
            path(&[(10., 1.), (10., 5.), (14., 5.)]);
        }
        1 => path(&[
            (1., 13.),
            (1., 4.),
            (6., 4.),
            (8., 6.),
            (15., 6.),
            (13., 13.),
            (1., 13.),
        ]),
        2 => {
            path(&[
                (2., 2.),
                (12., 2.),
                (15., 5.),
                (15., 14.),
                (2., 14.),
                (2., 2.),
            ]);
            path(&[(5., 2.), (5., 7.), (11., 7.), (11., 2.)]);
            path(&[(5., 14.), (5., 10.), (12., 10.), (12., 14.)]);
        }
        3 => {
            path(&[(8., 1.), (8., 15.)]);
            path(&[(1., 8.), (15., 8.)]);
            path(&[(5., 4.), (8., 1.), (11., 4.)]);
            path(&[(5., 12.), (8., 15.), (11., 12.)]);
            path(&[(4., 5.), (1., 8.), (4., 11.)]);
            path(&[(12., 5.), (15., 8.), (12., 11.)]);
        }
        4 => {
            for i in 0..16 {
                let a = (i as f32 * 0.28 + 0.3).min(4.7);
                let b = ((i + 1) as f32 * 0.28 + 0.3).min(4.7);
                path(&[
                    (8. + 6. * a.cos(), 8. + 6. * a.sin()),
                    (8. + 6. * b.cos(), 8. + 6. * b.sin()),
                ]);
            }
            path(&[(5., 3.), (8., 2.), (6., 6.)]);
        }
        5 => {
            path(&[(2., 14.), (13., 3.), (8., 3.)]);
            path(&[(13., 3.), (13., 8.)]);
            path(&[(2., 9.), (2., 14.), (7., 14.)]);
        }
        6 => {
            path(&[
                (3., 3.),
                (3., 9.),
                (4., 12.),
                (8., 15.),
                (12., 12.),
                (13., 9.),
                (13., 3.),
            ]);
            path(&[(3., 7.), (6., 7.)]);
            path(&[(10., 7.), (13., 7.)]);
        }
        7 => {
            circle(7., 7., 5.);
            path(&[(11., 11.), (15., 15.)]);
        }
        8 => {}
        _ => {}
    }

    let segments = segments.borrow();
    let mut result = Vec::with_capacity(32 * 32 * 4);
    for y in 0..32 {
        for x in 0..32 {
            let mut covered = 0;
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = (x as f32 + (sx as f32 + 0.5) / 4.) / 2.;
                    let py = (y as f32 + (sy as f32 + 0.5) / 4.) / 2.;
                    let inside = if index == 8 {
                        (2.0..=14.0).contains(&py)
                            && px >= 4.
                            && px <= 14. - (py - 8.).abs() * (10. / 6.)
                    } else {
                        segments.iter().any(|&((ax, ay), (bx, by))| {
                            let (dx, dy) = (bx - ax, by - ay);
                            let t = (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy))
                                .clamp(0., 1.);
                            (px - ax - t * dx).powi(2) + (py - ay - t * dy).powi(2)
                                <= 0.62_f32.powi(2)
                        })
                    };
                    covered += usize::from(inside);
                }
            }
            result.extend_from_slice(&[255, 255, 255, (covered * 255 / 16) as u8]);
        }
    }
    result
}

thread_local! {
    static ICONS: RefCell<[u32; 9]> = const { RefCell::new([0; 9]) };
}

pub fn draw(index: usize, x: f32, y: f32) {
    if index >= 9 {
        return;
    }
    ICONS.with(|icons| unsafe {
        let mut icons = icons.borrow_mut();
        if icons[index] == 0 {
            glGenTextures(1, &mut icons[index]);
            glBindTexture(0x0de1, icons[index]);
            glTexParameteri(0x0de1, 0x2801, 0x2601);
            glTexParameteri(0x0de1, 0x2800, 0x2601);
            glTexParameteri(0x0de1, 0x2802, 0x812f);
            glTexParameteri(0x0de1, 0x2803, 0x812f);
            let data = pixels(index);
            glTexImage2D(
                0x0de1,
                0,
                0x1908,
                32,
                32,
                0,
                0x1908,
                0x1401,
                data.as_ptr().cast(),
            );
        }
        let texture = glIsEnabled(0x0de1) != 0;
        let blend = glIsEnabled(0x0be2) != 0;
        glEnable(0x0de1);
        glEnable(0x0be2);
        glBlendFunc(0x0302, 0x0303);
        glBindTexture(0x0de1, icons[index]);
        if index == 8 {
            glColor4f(0.46, 0.79, 0.58, 1.);
        } else {
            glColor4f(0.76, 0.78, 0.81, 1.);
        }
        glBegin(0x0007);
        for (u, v) in [(0., 0.), (1., 0.), (1., 1.), (0., 1.)] {
            glTexCoord2f(u, v);
            glVertex3f(x + u * 14., y + v * 14., 0.);
        }
        glEnd();
        if !texture {
            glDisable(0x0de1);
        }
        if !blend {
            glDisable(0x0be2);
        }
    });
}
