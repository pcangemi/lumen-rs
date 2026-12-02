//! Rounded textiles and small architectural fittings.
use super::Scene;
use crate::geometry::Primitive;
use glam::{Mat3, Vec2, Vec3};
use std::f32::consts::{PI, TAU};

/// A compressed superellipsoid with small seam-adjacent wrinkles, not a flat fabric decal.
pub(super) fn cushion(
    scene: &mut Scene,
    center: Vec3,
    half: Vec3,
    yaw: f32,
    material: usize,
    phase: f32,
) {
    let rotation = Mat3::from_rotation_y(yaw);
    let exponent = if half.y < 0.15 { 0.50 } else { 0.68 };
    let signed_power = |x: f32| x.signum() * x.abs().powf(exponent);
    let surface = |u: f32, v: f32| {
        let a = u * TAU;
        let b = (v - 0.5) * PI;
        let p = Vec3::new(
            signed_power(b.cos()) * signed_power(a.cos()),
            signed_power(b.sin()),
            signed_power(b.cos()) * signed_power(a.sin()),
        );
        let wrinkle = 0.0018
            * (a * 19.0 + phase + b * 3.0).sin()
            * (b * 11.0 + phase).sin()
            * b.cos().powi(2);
        center + rotation * (half * p + p * wrinkle)
    };
    let normal = |u: f32, v: f32| {
        let a = surface(u + 0.0001, v) - surface(u - 0.0001, v);
        let b = surface(u, (v + 0.0001).min(0.99999)) - surface(u, (v - 0.0001).max(0.00001));
        b.cross(a).normalize_or_zero()
    };
    const COLS: usize = 96;
    const ROWS: usize = 40;
    for row in 0..ROWS {
        for col in 0..COLS {
            let uv = [
                Vec2::new(col as f32 / COLS as f32, row as f32 / ROWS as f32),
                Vec2::new((col + 1) as f32 / COLS as f32, row as f32 / ROWS as f32),
                Vec2::new(
                    (col + 1) as f32 / COLS as f32,
                    (row + 1) as f32 / ROWS as f32,
                ),
                Vec2::new(col as f32 / COLS as f32, (row + 1) as f32 / ROWS as f32),
            ];
            for tri in [[0, 2, 1], [0, 3, 2]] {
                let p = tri.map(|i| surface(uv[i].x, uv[i].y.clamp(0.00001, 0.99999)));
                if (p[1] - p[0]).cross(p[2] - p[0]).length_squared() > 1e-16 {
                    scene.primitives.push(Primitive::triangle(
                        p,
                        Some(tri.map(|i| normal(uv[i].x, uv[i].y.clamp(0.00002, 0.99998)))),
                        tri.map(|i| uv[i]),
                        material,
                    ));
                }
            }
        }
    }
    let seam: Vec<_> = (0..=COLS)
        .map(|i| surface(i as f32 / COLS as f32, 0.50))
        .collect();
    tube(scene, &seam, 0.0015, material);
}

pub(super) fn cylinder(scene: &mut Scene, base: Vec3, radius: f32, height: f32, material: usize) {
    for i in 0..32 {
        let a = TAU * i as f32 / 32.0;
        let b = TAU * (i + 1) as f32 / 32.0;
        let na = Vec3::new(a.cos(), 0.0, a.sin());
        let nb = Vec3::new(b.cos(), 0.0, b.sin());
        let points = [
            base + na * radius,
            base + nb * radius,
            base + nb * radius + Vec3::Y * height,
            base + na * radius + Vec3::Y * height,
        ];
        for indices in [[0, 2, 1], [0, 3, 2]] {
            let normals = [na, nb, nb, na];
            scene.primitives.push(Primitive::triangle(
                indices.map(|j| points[j]),
                Some(indices.map(|j| normals[j])),
                [Vec2::ZERO; 3],
                material,
            ));
        }
        scene.primitives.push(Primitive::triangle(
            [base, points[0], points[1]],
            None,
            [Vec2::ZERO; 3],
            material,
        ));
        scene.primitives.push(Primitive::triangle(
            [base + Vec3::Y * height, points[2], points[3]],
            None,
            [Vec2::ZERO; 3],
            material,
        ));
    }
}

pub(super) fn ring(scene: &mut Scene, center: Vec3, radius: f32, material: usize) {
    let points: Vec<_> = (0..=48)
        .map(|i| {
            let a = TAU * i as f32 / 48.0;
            center + Vec3::new(a.cos(), 0.0, a.sin()) * radius
        })
        .collect();
    tube(scene, &points, 0.0015, material);
}

pub(super) fn tube(scene: &mut Scene, points: &[Vec3], radius: f32, material: usize) {
    for (i, pair) in points.windows(2).enumerate() {
        let tangent = (pair[1] - pair[0]).normalize();
        let (u, v) = crate::rng::basis(tangent);
        for side in 0..12 {
            let angle = |s: usize| TAU * s as f32 / 12.0;
            let normals = [
                u * angle(side).cos() + v * angle(side).sin(),
                u * angle(side + 1).cos() + v * angle(side + 1).sin(),
            ];
            let p = [
                pair[0] + normals[0] * radius,
                pair[0] + normals[1] * radius,
                pair[1] + normals[1] * radius,
                pair[1] + normals[0] * radius,
            ];
            for tri in [[0, 1, 2], [0, 2, 3]] {
                let n = [normals[0], normals[1], normals[1], normals[0]];
                scene.primitives.push(Primitive::triangle(
                    tri.map(|j| p[j]),
                    Some(tri.map(|j| n[j])),
                    [Vec2::ZERO; 3],
                    material,
                ));
            }
        }
        if i == 0 {
            scene.add_sphere(pair[0], radius, material);
        }
        scene.add_sphere(pair[1], radius, material);
    }
}
