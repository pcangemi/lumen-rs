//! Physical surface relief. Geometry, shadows and reflections share the same mesh.
use super::*;

pub(super) struct Relief {
    material: usize,
    height: usize,
    coverage: f32,
    depth: f32,
}

impl Relief {
    pub fn load(
        scene: &mut Scene,
        material: usize,
        name: &str,
        coverage: f32,
        depth: f32,
    ) -> Result<Self> {
        let height = scene.textures.load_data(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("assets/textures/coastal")
                .join(name)
                .join("height.png"),
        )?;

        scene.textures.decode_pending()?;
        let mut finish = scene.materials[material];
        // Explicit UVs prevent the projection axis changing on displaced edges.
        // The source macro normal map must not tilt the displaced surface twice.
        finish.detail[3] = 1.0;
        finish.maps[0] = 0;
        let material = scene.add_material(finish);
        Ok(Self {
            material,
            height,
            coverage,
            depth,
        })
    }

    pub fn panel(&self, scene: &mut Scene, origin: Vec3, u: Vec3, v: Vec3, phase: Vec2) {
        let width = u.length();
        let height = v.length();
        let tangent = u / width;
        let bitangent = v / height;
        let normal = tangent.cross(bitangent);
        let nx = (width / 0.012).ceil().max(1.0) as usize;
        let ny = (height / 0.012).ceil().max(1.0) as usize;
        let sample = |x: f32, y: f32| {
            let uv = Vec2::new(x, y) / self.coverage + phase;
            let edge = (x.min(width - x).min(y.min(height - y)) / 0.025).clamp(0.0, 1.0);
            0.001 + self.depth * scene.textures.sample(self.height, uv).x * edge
        };
        let mut vertices = Vec::with_capacity((nx + 1) * (ny + 1));
        for iy in 0..=ny {
            for ix in 0..=nx {
                let x = ix as f32 / nx as f32 * width;
                let y = iy as f32 / ny as f32 * height;
                let e = 0.003;
                let dx = (sample((x + e).min(width), y) - sample((x - e).max(0.0), y))
                    / ((x + e).min(width) - (x - e).max(0.0));
                let dy = (sample(x, (y + e).min(height)) - sample(x, (y - e).max(0.0)))
                    / ((y + e).min(height) - (y - e).max(0.0));
                vertices.push((
                    origin + tangent * x + bitangent * y + normal * sample(x, y),
                    (normal - tangent * dx - bitangent * dy).normalize(),
                    Vec2::new(x, y) / self.coverage + phase,
                ));
            }
        }
        for iy in 0..ny {
            for ix in 0..nx {
                let a = iy * (nx + 1) + ix;
                for ids in [[a, a + 1, a + nx + 2], [a, a + nx + 2, a + nx + 1]] {
                    scene.primitives.push(Primitive::triangle(
                        ids.map(|i| vertices[i].0),
                        Some(ids.map(|i| vertices[i].1)),
                        ids.map(|i| vertices[i].2),
                        self.material,
                    ));
                }
            }
        }
    }
}

/// Individual boards carry UV grain along their length, with recessed seams.
pub(super) fn timber_front(scene: &mut Scene, min: Vec3, max: Vec3, material: usize) {
    let mut finish = scene.materials[material];
    finish.detail[3] = 1.0;
    let material = scene.add_material(finish);
    let count = ((max.y - min.y) / 0.16).ceil() as usize;
    let pitch = (max.y - min.y) / count as f32;
    for i in 0..count {
        let y = min.y + i as f32 * pitch;
        let start = scene.primitives.len();
        scene.rounded_box(
            Vec3::new(min.x, y + 0.002, min.z),
            Vec3::new(max.x, y + pitch - 0.002, max.z),
            0.002,
            material,
        );
        for p in &mut scene.primitives[start..] {
            let a = unpack_vec3(p.p0);
            let points = [a, a + unpack_vec3(p.p1), a + unpack_vec3(p.p2)];
            let uv = points.map(|p| {
                Vec2::new(
                    (i % 5) as f32 * 0.2 + 0.018 + (p.y - y) / pitch * 0.16,
                    (p.x - min.x) / 1.13 + (i as f32 * 0.731).fract(),
                )
            });
            p.uv01 = [uv[0].x, uv[0].y, uv[1].x, uv[1].y];
            p.uv2 = [uv[2].x, uv[2].y, 0.0, 0.0];
        }
    }
}
