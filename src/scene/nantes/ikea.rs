//! Local, full-source product meshes. Repeated chairs share their material maps.
use super::Scene;
use crate::geometry::{pack_vec3, unpack_vec3};
use anyhow::{Result, ensure};
use glam::{Mat3, Vec3};
use std::path::Path;

pub(super) fn furnishings(scene: &mut Scene) -> Result<()> {
    place(
        scene,
        "lisabo",
        &[
            // Front is +Z in the source meshes. Both dining chairs face the table.
            (Vec3::new(7.21, 0.0, 2.58), 90.0),
            (Vec3::new(8.54, 0.0, 2.58), -90.0),
            // Desk chairs face the worktop and tuck underneath it when unused.
            (Vec3::new(1.43, 0.0, 0.91), -90.0),
            (Vec3::new(1.43, 0.0, 2.15), -90.0),
        ],
    )?;
    place(scene, "poang", &[(Vec3::new(7.10, 0.0, 5.75), 90.0)])?;
    place(scene, "stockholm", &[(Vec3::new(8.55, 0.0, 5.65), 0.0)])
}

/// Keep catalogue dimensions: only rigid placement is allowed here.
fn place(scene: &mut Scene, name: &str, placements: &[(Vec3, f32)]) -> Result<()> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(".runtime/assets/ikea")
        .join(name)
        .join(format!("{name}.obj"));
    ensure!(
        path.is_file(),
        "Missing IKEA study model {name}. Run Blender --background --disable-autoexec \
         --python-exit-code 1 --python scripts/prepare-ikea-assets.py \
         (see docs/nantes-apartment.txt)."
    );
    let start = scene.primitives.len();
    scene.import_obj(&path, Vec3::ZERO, 1.0, 0.0, None)?;
    let mesh = scene.primitives.split_off(start);
    for &(position, yaw) in placements {
        let rotation = Mat3::from_rotation_y(yaw.to_radians());
        for original in &mesh {
            let mut placed = *original;
            placed.p0 = pack_vec3(position + rotation * unpack_vec3(original.p0), 0.0);
            // Triangle p1/p2 are edge vectors, so translation only applies to p0.
            placed.p1 = pack_vec3(rotation * unpack_vec3(original.p1), 0.0);
            placed.p2 = pack_vec3(rotation * unpack_vec3(original.p2), 0.0);
            placed.n0 = pack_vec3(rotation * unpack_vec3(original.n0), 0.0);
            placed.n1 = pack_vec3(rotation * unpack_vec3(original.n1), 0.0);
            placed.n2 = pack_vec3(rotation * unpack_vec3(original.n2), 0.0);
            scene.primitives.push(placed);
        }
    }
    Ok(())
}
