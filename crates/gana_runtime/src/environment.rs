type V = [f32; 3];
fn unit(v: V) -> Option<V> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    (n.is_finite() && n > 1e-6).then(|| v.map(|x| x / n))
}
fn dot(a: V, b: V) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Weather {
    pub wind: [f32; 3],
    pub cloud: f32,
    pub rain: f32,
    pub snow: f32,
    pub wetness: f32,
    /// Meteorological visibility in metres.
    pub visibility: f32,
}
impl Default for Weather {
    fn default() -> Self {
        Self {
            wind: [0.; 3],
            cloud: 0.1,
            rain: 0.,
            snow: 0.,
            wetness: 0.,
            visibility: 20_000.,
        }
    }
}
impl Weather {
    fn validate(self) -> bool {
        self.wind.iter().all(|v| v.is_finite() && v.abs() <= 200.)
            && [self.cloud, self.rain, self.snow, self.wetness]
                .iter()
                .all(|v| v.is_finite() && (0. ..=1.).contains(v))
            && self.visibility.is_finite()
            && (1. ..=1e7).contains(&self.visibility)
            && self.rain + self.snow <= 1.00001
    }
    fn blend(self, b: Self, t: f32) -> Self {
        let mix = |x, y| x * (1. - t) + y * t;
        Self {
            wind: std::array::from_fn(|i| mix(self.wind[i], b.wind[i])),
            cloud: mix(self.cloud, b.cloud),
            rain: mix(self.rain, b.rain),
            snow: mix(self.snow, b.snow),
            wetness: mix(self.wetness, b.wetness),
            visibility: mix(self.visibility, b.visibility),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct WeatherKey {
    pub hour: f32,
    pub weather: Weather,
}

/// A cyclic 24-hour weather schedule with smooth transitions.
#[derive(Clone, Debug)]
pub struct WeatherTimeline {
    keys: Vec<WeatherKey>,
}
impl WeatherTimeline {
    pub fn new(mut keys: Vec<WeatherKey>) -> Result<Self, String> {
        if keys.is_empty()
            || keys.len() > 1024
            || keys.iter().any(|k| {
                !k.hour.is_finite() || !(0. ..24.).contains(&k.hour) || !k.weather.validate()
            })
        {
            return Err("Invalid weather timeline".into());
        }
        keys.sort_by(|a, b| a.hour.total_cmp(&b.hour));
        if keys.windows(2).any(|w| w[0].hour == w[1].hour) {
            return Err("Duplicate weather hour".into());
        }
        Ok(Self { keys })
    }
    pub fn sample(&self, hour: f64) -> Result<Weather, String> {
        if !hour.is_finite() {
            return Err("Invalid time of day".into());
        }
        if self.keys.len() == 1 {
            return Ok(self.keys[0].weather);
        }
        let h = hour.rem_euclid(24.) as f32;
        let upper = self.keys.partition_point(|k| k.hour <= h);
        let a = self.keys[(upper + self.keys.len() - 1) % self.keys.len()];
        let b = self.keys[upper % self.keys.len()];
        let span = (b.hour - a.hour).rem_euclid(24.);
        let t = ((h - a.hour).rem_euclid(24.) / span).clamp(0., 1.);
        Ok(a.weather.blend(b.weather, t * t * (3. - 2. * t)))
    }
}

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
