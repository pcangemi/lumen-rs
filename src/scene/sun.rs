//! Deterministic solar-time lighting controls for the coastal environment.
use super::*;
use serde::{Deserialize, Serialize};

/// Local solar time for a fixed late-summer solar arc at Carmel's latitude.
/// Azimuth is an artistic compass override: 0 = +Z, 90 = +X.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SunSettings {
    pub hour: f32,
    pub azimuth: f32,
}
impl Default for SunSettings {
    fn default() -> Self {
        Self {
            hour: 18.5,
            azimuth: 230.0,
        }
    }
}
impl SunSettings {
    pub fn validate(self) -> Result<()> {
        ensure!(
            self.hour.is_finite() && (0.0..24.0).contains(&self.hour),
            "Solar time must be in [0, 24)"
        );
        ensure!(
            self.azimuth.is_finite() && (0.0..360.0).contains(&self.azimuth),
            "Sun azimuth must be in [0, 360)"
        );
        Ok(())
    }
    pub fn elevation(self) -> f32 {
        let latitude = 36.55_f32.to_radians();
        let declination = 15.0_f32.to_radians();
        let angle = ((self.hour - 12.0) * 15.0).to_radians();
        (latitude.sin() * declination.sin() + latitude.cos() * declination.cos() * angle.cos())
            .clamp(-1.0, 1.0)
            .asin()
    }
    pub fn direction(self) -> Vec3 {
        let elevation = self.elevation();
        let azimuth = self.azimuth.to_radians();
        Vec3::new(
            elevation.cos() * azimuth.sin(),
            elevation.sin(),
            elevation.cos() * azimuth.cos(),
        )
    }
    fn environment_orientation(self, source: Vec3) -> glam::Quat {
        let target = self.direction();
        let yaw = glam::Quat::from_rotation_y(target.z.atan2(target.x) - source.z.atan2(source.x));
        (glam::Quat::from_rotation_arc(yaw * target, source) * yaw).normalize()
    }
    fn photographed_sun(self, scene: &Scene, texture: usize) -> Vec3 {
        let [offset, width, height, _] = scene.textures.descriptors[texture];
        let pixels = &scene.textures.pixels[offset as usize..][..(width * height / 2) as usize];
        let brightest = pixels
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| {
                let luminance = |p: &&[f32; 4]| p[0] * 0.2126 + p[1] * 0.7152 + p[2] * 0.0722;
                luminance(a).total_cmp(&luminance(b))
            })
            .map_or(0, |(i, _)| i as u32);
        let longitude = ((brightest % width) as f32 + 0.5) / width as f32 * TAU - PI;
        let elevation = PI * (0.5 - ((brightest / width) as f32 + 0.5) / height as f32);
        Vec3::new(
            elevation.cos() * longitude.cos(),
            elevation.sin(),
            elevation.cos() * longitude.sin(),
        )
    }
    pub(super) fn apply(self, scene: &mut Scene) -> Result<()> {
        self.validate()?;
        let elevation = self.elevation();
        let day = elevation.to_degrees() > 8.0;
        let name = if day {
            "kloofendal_48d_partly_cloudy_puresky"
        } else {
            "the_sky_is_on_fire"
        };
        let texture = scene.textures.load_data(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("assets/environments")
                .join(format!("{name}.hdr")),
        )?;
        // Orient the photographed sky around the requested solar direction.
        // One radiance field drives visibility, reflections and GI;
        // adding an independent sun would count that source a second time.
        let source = if day {
            self.photographed_sun(scene, texture)
        } else {
            // The sunset is cloud-obscured. Anchor its orange horizon manually;
            // selecting the brightest pixel instead locks onto a street light.
            let longitude = 0.69 * TAU - PI;
            let elevation = 0.01 * PI;
            Vec3::new(
                elevation.cos() * longitude.cos(),
                elevation.sin(),
                elevation.cos() * longitude.sin(),
            )
        };
        let brightness = if day {
            0.52
        } else {
            0.22 * ((elevation.to_degrees() + 9.0) / 12.0).clamp(0.008, 1.0)
        };
        scene.environment_map = Some(EnvironmentMap {
            texture,
            intensity: brightness,
            rotation: 0.0,
            horizon_fade: 0.0,
            orientation: self.environment_orientation(source),
        });
        scene.sky = Vec3::new(0.25, 0.36, 0.55) * brightness;
        scene.horizon = Vec3::new(0.6, 0.38, 0.25) * brightness;
        Ok(())
    }
}
use std::f32::consts::{PI, TAU};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn photographed_sun_tracks_both_time_and_azimuth() {
        let source = Vec3::new(0.31, 0.09, -0.92).normalize();
        for hour in [0.0, 8.0, 12.0, 18.5, 22.0] {
            for azimuth in [0.0, 90.0, 180.0, 270.0, 359.0] {
                let settings = SunSettings { hour, azimuth };
                let map = settings.environment_orientation(source);
                assert!((map * settings.direction() - source).length() < 1e-5);
                assert!((map.length_squared() - 1.0).abs() < 1e-5);
            }
        }
    }
    #[test]
    fn solar_arc_and_compass_are_consistent() {
        let noon = SunSettings {
            hour: 12.0,
            azimuth: 90.0,
        };
        assert!(noon.elevation() > 60.0_f32.to_radians());
        assert!(SunSettings { hour: 0.0, ..noon }.direction().y < 0.0);
        assert!(noon.direction().x > 0.0);
        assert!(noon.direction().z.abs() < 1e-6);
        assert!((noon.direction().length() - 1.0).abs() < 1e-6);
        assert!(
            SunSettings {
                hour: f32::NAN,
                ..noon
            }
            .validate()
            .is_err()
        );
        assert!(
            SunSettings {
                azimuth: 360.0,
                ..noon
            }
            .validate()
            .is_err()
        );
    }
}
