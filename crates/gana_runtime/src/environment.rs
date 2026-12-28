type V = [f32; 3];
fn unit(v: V) -> Option<V> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    (n.is_finite() && n > 1e-6).then(|| v.map(|x| x / n))
}
fn dot(a: V, b: V) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

pub use gana_core::{Weather, WeatherKey, WeatherTimeline};

/// Approximate solar direction in east, up, north coordinates.
pub fn sun_direction(latitude_degrees: f64, day: u16, solar_hour: f64) -> Result<V, String> {
    if !latitude_degrees.is_finite()
        || !(-90. ..=90.).contains(&latitude_degrees)
        || !(1..=366).contains(&day)
        || !solar_hour.is_finite()
    {
        return Err("Invalid solar coordinates".into());
    }
    let lat = latitude_degrees.to_radians();
    let decl =
        23.44_f64.to_radians() * (std::f64::consts::TAU * (284. + f64::from(day)) / 365.25).sin();
    let angle = (solar_hour.rem_euclid(24.) - 12.) * std::f64::consts::PI / 12.;
    let v = [
        -decl.cos() * angle.sin(),
        lat.sin() * decl.sin() + lat.cos() * decl.cos() * angle.cos(),
        lat.cos() * decl.sin() - lat.sin() * decl.cos() * angle.cos(),
    ];
    unit(v.map(|x| x as f32)).ok_or_else(|| "Invalid sun direction".into())
}

#[derive(Clone, Copy, Debug)]
pub struct HeightFog {
    pub density: f32,
    pub base_height: f32,
    pub falloff: f32,
}
impl HeightFog {
    /// Analytic transmittance through an exponential height density field.
    pub fn transmittance(self, from: V, to: V) -> Result<f32, String> {
        if !self.density.is_finite()
            || self.density < 0.
            || !self.base_height.is_finite()
            || !self.falloff.is_finite()
            || self.falloff < 0.
            || !from.iter().chain(&to).all(|v| v.is_finite())
        {
            return Err("Invalid fog parameters".into());
        }
        let delta: [f64; 3] = std::array::from_fn(|i| f64::from(to[i]) - f64::from(from[i]));
        let distance = delta.iter().map(|v| v * v).sum::<f64>().sqrt();
        let exponent = (-f64::from(self.falloff)
            * (f64::from(from[1]) - f64::from(self.base_height)))
        .clamp(-50., 50.);
        let dh = -f64::from(self.falloff) * delta[1];
        let integral = if dh.abs() < 1e-6 {
            1. + dh / 2.
        } else if dh.abs() <= 50. {
            dh.exp_m1() / dh
        } else {
            let end = (exponent + dh).clamp(-50., 50.);
            return Ok(
                (-f64::from(self.density) * distance * (end.exp() - exponent.exp()) / dh)
                    .exp()
                    .clamp(0., 1.) as f32,
            );
        };
        let optical = f64::from(self.density) * distance * exponent.exp() * integral;
        Ok((-optical).exp().clamp(0., 1.) as f32)
    }
}

/// Low-cost analytic sky radiance approximation in linear RGB.
pub fn sky_radiance(view: V, sun: V, cloud: f32) -> Result<V, String> {
    let view = unit(view).ok_or("Invalid sky view direction")?;
    let sun = unit(sun).ok_or("Invalid sky sun direction")?;
    if !cloud.is_finite() || !(0. ..=1.).contains(&cloud) {
        return Err("Invalid cloud coverage".into());
    }
    let mu = dot(view, sun).clamp(-1., 1.);
    let rayleigh = 0.75 * (1. + mu * mu);
    let g = 0.76_f32;
    let mie = (1. - g * g) / (1. + g * g - 2. * g * mu).max(0.001).powf(1.5);
    let daylight = (sun[1] * 8. + 0.1).clamp(0.015, 1.);
    let horizon = (1. - view[1].abs()).powi(3);
    let disk = ((mu - 0.99975) / 0.0002).clamp(0., 1.);
    let blue = [0.18, 0.38, 0.85];
    let haze = [0.8, 0.62, 0.42];
    Ok(std::array::from_fn(|i| {
        let clear = blue[i] * rayleigh * (1. - 0.55 * horizon)
            + haze[i] * (0.28 * horizon + 0.035 * mie)
            + disk * [12., 10., 7.][i];
        (clear * (1. - cloud * 0.75) + cloud * 0.75 * [0.55, 0.58, 0.62][i]) * daylight
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn weather_wraps_across_midnight() {
        let clear = Weather::default();
        let rain = Weather {
            rain: 1.,
            wetness: 1.,
            ..clear
        };
        let timeline = WeatherTimeline::new(vec![
            WeatherKey {
                hour: 6.,
                weather: clear,
            },
            WeatherKey {
                hour: 18.,
                weather: rain,
            },
        ])
        .unwrap();
        assert!((timeline.sample(0.).unwrap().rain - 0.5).abs() < 1e-5);
        assert_eq!(timeline.sample(24.).unwrap(), timeline.sample(0.).unwrap());
    }
    #[test]
    fn fog_is_symmetric_and_sun_is_above_at_noon() {
        let fog = HeightFog {
            density: 0.01,
            base_height: 0.,
            falloff: 0.02,
        };
        let a = [0., 0., 0.];
        let b = [100., 30., 0.];
        assert!((fog.transmittance(a, b).unwrap() - fog.transmittance(b, a).unwrap()).abs() < 1e-5);
        let sun = sun_direction(0., 80, 12.).unwrap();
        assert!(sun[1] > 0.99);
        assert!(sky_radiance([0., 1., 0.], sun, 0.)
            .unwrap()
            .iter()
            .all(|v| v.is_finite()));
    }
}
