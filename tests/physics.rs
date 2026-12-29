use glam::{Vec2, Vec3};
use lumen_rs::{
    bvh::{Bvh, box_hit},
    geometry::{Primitive, Ray},
    material::{Material, fresnel},
    render::{self, RenderSettings},
    rng::Rng,
    scene,
};

fn environment_fixture() -> scene::Scene {
    let mut scene = scene::preset("studio", 1.5).unwrap();
    scene.primitives.clear();
    scene.medium = None;
    scene.add_sphere(Vec3::X * 100.0, 1.0, 0);
    scene.camera = lumen_rs::camera::Camera::new(Vec3::ZERO, Vec3::Y, 90.0, 1.5, 0.0, 1.0);
    scene.textures = lumen_rs::texture::TextureAtlas::from_linear(
        4,
        2,
        vec![[4.0, 0.0, 0.0, 0.0]; 4]
            .into_iter()
            .chain(vec![[0.0, 2.0, 0.0, 0.0]; 4])
            .collect(),
    );
    scene.environment_map = Some(scene::EnvironmentMap {
        texture: 0,
        intensity: 0.5,
        rotation: 0.0,
        horizon_fade: 0.0,
        orientation: glam::Quat::IDENTITY,
    });
    scene.finish().unwrap();
    scene
}

#[test]
fn hdr_environment_preserves_radiance_and_clamps_poles() {
    let mut scene = environment_fixture();
    assert_eq!(scene.environment(Vec3::Y), Vec3::new(2.0, 0.0, 0.0));
    assert_eq!(scene.environment(-Vec3::Y), Vec3::new(0.0, 1.0, 0.0));
    let left = scene.environment(Vec3::new(-1.0, 0.3, 1e-6).normalize());
    let right = scene.environment(Vec3::new(-1.0, 0.3, -1e-6).normalize());
    assert!((left - right).length() < 1e-5);
    scene.environment_map.as_mut().unwrap().horizon_fade = 0.25;
    assert_eq!(scene.environment(-Vec3::Y), scene.horizon);
    assert_eq!(scene.environment(Vec3::X), scene.horizon);

    // Distinct longitude columns expose a mirrored map or the wrong rotation sign.
    for (i, texel) in scene.textures.pixels.iter_mut().enumerate() {
        *texel = [(i % 4) as f32, 0.0, 0.0, 0.0];
    }
    scene.environment_map.as_mut().unwrap().horizon_fade = 0.0;
    assert_eq!(scene.environment(Vec3::X).x, 0.75);
    assert_eq!(scene.environment(Vec3::Z).x, 1.25);
    scene.environment_map.as_mut().unwrap().rotation = std::f32::consts::FRAC_PI_2;
    assert_eq!(scene.environment(Vec3::X).x, 1.25);

    let mut rotated = environment_fixture();
    rotated.environment_map.as_mut().unwrap().orientation =
        glam::Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
    assert!((rotated.environment(Vec3::X) - Vec3::new(2.0, 0.0, 0.0)).length() < 1e-6);
    assert!((rotated.environment(-Vec3::X) - Vec3::new(0.0, 1.0, 0.0)).length() < 1e-6);
    rotated.environment_map.as_mut().unwrap().orientation =
        glam::Quat::from_xyzw(0.0, 0.0, 0.0, 2.0);
    assert!(rotated.finish().is_err());
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires a native Metal device"]
fn metal_hdr_environment_matches_cpu() {
    let mut scene = environment_fixture();
    for (i, texel) in scene.textures.pixels.iter_mut().enumerate() {
        texel[2] = (i % 4) as f32;
    }
    let map = scene.environment_map.as_mut().unwrap();
    map.rotation = 0.37;
    map.horizon_fade = 0.4;
    map.orientation = glam::Quat::from_rotation_z(0.63) * glam::Quat::from_rotation_x(-0.28);
    let settings = RenderSettings {
        width: 24,
        height: 16,
        samples: 8,
        max_depth: 4,
        ..Default::default()
    };
    let cpu = render::cpu(&scene, settings).unwrap();
    // Both kernels draw the CPU's camera samples when stratification is off.
    use lumen_rs::metal_backend::{MetalRenderer, MetalTuning};
    let queued = MetalTuning {
        split_geometry: true,
        bvh4: true,
        wavefront: true,
        light_grid: true,
        ..Default::default()
    };
    for tuning in [MetalTuning::default(), queued] {
        let gpu = MetalRenderer::with_tuning(&scene, tuning)
            .unwrap()
            .render(scene.camera, settings, &Default::default(), false, |_| {})
            .unwrap();
        for (a, b) in cpu.pixels.iter().zip(&gpu.pixels) {
            assert!(
                (*a - *b).abs().max_element() < 0.0001,
                "HDR environment mismatch: {a:?} {b:?} with {tuning:?}"
            );
        }
        assert_eq!(gpu.stats.invalid_samples, 0);
    }
}

#[test]
fn bvh_matches_brute_force_for_random_and_axis_aligned_rays() {
    let mut rng = Rng::new(1, 2, 3);
    let mut primitives = Vec::new();
    for _ in 0..200 {
        primitives.push(Primitive::sphere(
            rng.sphere() * rng.uniform() * 8.0,
            0.1 + rng.uniform(),
            0,
        ));
    }
    for _ in 0..100 {
        let p = rng.sphere() * 5.0;
        primitives.push(Primitive::triangle(
            [p, p + rng.sphere(), p + rng.sphere()],
            None,
            [Vec2::ZERO; 3],
            0,
        ));
    }
    let bvh = Bvh::build(&mut primitives);
    assert!(bvh.depth < 63);
    for i in 0..5000 {
        let ray = Ray {
            origin: rng.sphere() * 12.0,
            direction: if i % 10 == 0 { Vec3::X } else { rng.sphere() },
        };
        let fast = bvh.intersect(&primitives, ray, f32::INFINITY, false);
        let slow = primitives
            .iter()
            .enumerate()
            .filter_map(|(j, p)| p.intersect(ray, f32::INFINITY, j))
            .min_by(|a, b| a.t.total_cmp(&b.t));
        assert_eq!(fast.is_some(), slow.is_some());
        if let (Some(a), Some(b)) = (fast, slow) {
            assert!((a.t - b.t).abs() < 1e-5);
        }
    }
}
#[test]
fn parallel_slab_rays_are_robust_on_boundaries() {
    assert!(box_hit(
        Vec3::ZERO,
        Vec3::ONE,
        Ray {
            origin: Vec3::new(0.0, 0.5, -1.0),
            direction: Vec3::Z
        },
        100.0
    ));
    assert!(!box_hit(
        Vec3::ZERO,
        Vec3::ONE,
        Ray {
            origin: Vec3::new(-0.01, 0.5, -1.0),
            direction: Vec3::Z
        },
        100.0
    ));
}
#[test]
fn dielectric_fresnel_and_total_internal_reflection() {
    assert!((fresnel(1.0, 1.0, 1.5) - 0.04).abs() < 1e-6);
    assert_eq!(fresnel(0.5, 1.5, 1.0), 1.0);
    assert!(fresnel(0.01, 1.0, 1.5) > 0.94);
}
#[test]
fn sphere_exit_and_triangle_barycentrics() {
    let p = Primitive::sphere(Vec3::ZERO, 1.0, 0);
    let h = p
        .intersect(
            Ray {
                origin: Vec3::ZERO,
                direction: Vec3::X,
            },
            100.0,
            0,
        )
        .unwrap();
    assert!(!h.front);
    assert_eq!(h.t, 1.0);
    assert_eq!(h.geometric, -Vec3::X);
    let t = Primitive::triangle(
        [Vec3::ZERO, Vec3::X, Vec3::Y],
        None,
        [Vec2::ZERO, Vec2::X, Vec2::Y],
        0,
    );
    let h = t
        .intersect(
            Ray {
                origin: Vec3::new(0.25, 0.25, 1.0),
                direction: -Vec3::Z,
            },
            100.0,
            0,
        )
        .unwrap();
    assert!((h.uv - Vec2::splat(0.25)).length() < 1e-6);
    assert!(h.front);
}
#[test]
fn millimeter_spheres_retain_silhouettes_at_room_scale() {
    let radius = 0.0035;
    let center = Vec3::new(3.0, 0.04, -2.0);
    let sphere = Primitive::sphere(center, radius, 0);
    for direction in [
        Vec3::X,
        Vec3::Y,
        Vec3::Z,
        Vec3::new(1.0, 2.0, 3.0).normalize(),
    ] {
        let tangent = direction.any_orthonormal_vector();
        for distance in [3.0, 10.0, 30.0] {
            for offset in [0.0, 0.8, 1.2] {
                let ray = Ray {
                    origin: center - direction * distance + tangent * (radius * offset),
                    direction,
                };
                let hit = sphere.intersect(ray, 100.0, 0);
                if offset > 1.0 {
                    assert!(hit.is_none(), "Ray outside a wool bead must miss");
                } else {
                    let hit = hit.expect("Ray inside a wool bead silhouette must hit");
                    let expected = distance - radius * (1.0_f32 - offset * offset).sqrt();
                    assert!((hit.t - expected).abs() < 5e-6);
                    assert!(hit.uv.is_finite());
                    assert!((hit.geometric.length() - 1.0).abs() < 1e-5);
                    assert!(hit.front);
                }
            }
        }
        let exit = sphere
            .intersect(
                Ray {
                    origin: center,
                    direction,
                },
                1.0,
                0,
            )
            .unwrap();
        assert!(!exit.front);
        assert!((exit.t - radius).abs() < 1e-6);
    }
}

#[test]
fn shadow_connections_do_not_hit_a_small_emitter_before_their_endpoint() {
    use lumen_rs::geometry::offset;

    let emitter = Primitive::sphere(Vec3::new(0.2, 2.533, -1.35), 0.0055, 0);
    let mut visible_connections = 0;
    for origin in [Vec3::new(0.2, 0.11, -1.35), Vec3::new(1.0, 0.11, 0.6)] {
        for sample in 0..4096 {
            let (point, normal) = emitter.sample(&mut Rng::new(0, sample, 42));
            let direction = (point - origin).normalize();
            if normal.dot(-direction) <= 0.0 {
                continue;
            }
            let endpoint = offset(point, normal, -direction);
            let delta = endpoint - origin;
            let ray = Ray {
                origin,
                direction: delta.normalize(),
            };
            assert!(
                emitter.intersect(ray, delta.length() - 1e-5, 0).is_none(),
                "A visible bulb must not shadow itself before the sampled endpoint"
            );
            visible_connections += 1;
        }
    }
    assert!(visible_connections > 3000);
}

#[test]
fn cloth_is_reciprocal_brighter_at_the_rim_and_does_not_create_energy() {
    let mut rng = Rng::new(3, 5, 7);
    let n = Vec3::Y;
    let mut reflected = |color: f32, fuzz: f32, wo: Vec3| {
        let mut m = Material::matte(Vec3::splat(color));
        m.surface[0] = 0.9;
        m.finish[0] = fuzz;
        let mut energy = 0.0;
        for _ in 0..40000 {
            let wi = m.sample(n, wo, &mut rng);
            let (f, pdf) = m.eval(Vec3::splat(color), n, wo, wi);
            let (g, _) = m.eval(Vec3::splat(color), n, wi, wo);
            assert!((f - g).length() < 1e-3 * (1.0 + f.length()));
            if pdf > 0.0 {
                energy += f.x * n.dot(wi).max(0.0) / pdf;
            }
        }
        energy / 40000.0
    };
    for degrees in [0.0_f32, 45.0, 70.0, 85.0] {
        let (x, y) = degrees.to_radians().sin_cos();
        let wo = Vec3::new(x, y, 0.0);
        let white = [reflected(1.0, 0.0, wo), reflected(1.0, 0.35, wo)];
        let dark = [reflected(0.1, 0.0, wo), reflected(0.1, 0.35, wo)];
        println!("{degrees}: white {white:?}, dark {dark:?}");
        assert!(white[1] <= 1.02, "{degrees}: {white:?}");
        assert!(
            degrees < 60.0 || dark[1] > dark[0] * 1.15,
            "{degrees}: {dark:?}"
        );
    }
}

#[test]
fn ggx_is_finite_reciprocal_and_does_not_create_energy() {
    let mut rng = Rng::new(8, 9, 10);
    let n = Vec3::Y;
    let wo = Vec3::new(0.3, 0.95, 0.0).normalize();
    for roughness in [0.03, 0.2, 0.6, 1.0] {
        for metal in [false, true] {
            let mut m = if metal {
                Material::metal(Vec3::splat(0.8), roughness)
            } else {
                Material::matte(Vec3::splat(0.8))
            };
            m.surface[0] = roughness;
            let mut energy = Vec3::ZERO;
            for _ in 0..20000 {
                let wi = m.sample(n, wo, &mut rng);
                let (f, pdf) = m.eval(Vec3::splat(0.8), n, wo, wi);
                let (g, _) = m.eval(Vec3::splat(0.8), n, wi, wo);
                assert!(f.is_finite() && pdf.is_finite());
                assert!((f - g).length() < 1e-3 * (1.0 + f.length()));
                if pdf > 0.0 {
                    energy += f * (n.dot(wi).max(0.0) / pdf);
                }
            }
            energy /= 20000.0;
            assert!(
                energy.max_element() <= 1.04,
                "{roughness} {metal}: {energy}"
            );
        }
    }
}
#[test]
fn obj_import_render_is_finite_and_deterministic_across_threads() {
    let s = scene::preset("studio", 1.5).unwrap();
    assert!(s.primitives.len() > 3000);
    let cfg = RenderSettings {
        width: 24,
        height: 16,
        samples: 8,
        max_depth: 8,
        ..Default::default()
    };
    let a = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap()
        .install(|| render::cpu(&s, cfg).unwrap());
    let b = rayon::ThreadPoolBuilder::new()
        .num_threads(3)
        .build()
        .unwrap()
        .install(|| render::cpu(&s, cfg).unwrap());
    assert_eq!(a.pixels, b.pixels);
    assert_eq!(a.stats.invalid_samples, 0);
    assert!(a.pixels.iter().any(|p| p.max_element() > 0.1));
}
#[test]
fn constant_environment_is_preserved_through_clear_glass() {
    let mut s = scene::preset("studio", 1.0).unwrap();
    s.primitives = vec![Primitive::sphere(Vec3::ZERO, 1.0, 0)];
    s.materials = vec![Material::glass(1.5, Vec3::ZERO)];
    s.sky = Vec3::ONE;
    s.horizon = Vec3::ONE;
    s.finish().unwrap();
    let mut sum = Vec3::ZERO;
    for i in 0..20000 {
        let mut r = Rng::new(2, i, 42);
        sum += lumen_rs::integrator::trace(
            &s,
            Ray {
                origin: Vec3::new(0.0, 0.0, 3.0),
                direction: -Vec3::Z,
            },
            &mut r,
            32,
        );
    }
    let mean = sum / 20000.0;
    assert!((mean - Vec3::ONE).abs().max_element() < 0.02, "{mean}");
}
#[test]
fn invalid_settings_and_scenes_are_rejected() {
    assert!(
        RenderSettings {
            width: 0,
            ..Default::default()
        }
        .validate()
        .is_err()
    );
    assert!(
        RenderSettings {
            samples: 0,
            ..Default::default()
        }
        .validate()
        .is_err()
    );
    assert!(
        RenderSettings {
            max_depth: 65,
            ..Default::default()
        }
        .validate()
        .is_err()
    );
    assert!(scene::preset("unknown", 1.0).is_err());
}
#[test]
fn gpu_records_have_exact_msl_layout() {
    assert_eq!(std::mem::size_of::<Primitive>(), 144);
    assert_eq!(std::mem::size_of::<Material>(), 128);
    assert_eq!(std::mem::size_of::<lumen_rs::bvh::Node>(), 48);
    assert_eq!(std::mem::size_of::<lumen_rs::camera::Camera>(), 64);
    assert_eq!(std::mem::size_of::<lumen_rs::scene::Light>(), 16);
}
/// The CPU cannot aim at the sun through a window pane: its paths find that tiny disc by
/// luck, so two means at 64 samples would compare luck. This sky is bright but has no sun.
#[cfg(target_os = "macos")]
fn replace_sun(scene: &mut scene::Scene) {
    let sky = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets/environments/belfast_sunset_puresky.hdr");
    let texture = scene.textures.load_data(&sky).unwrap();
    scene.textures.decode_pending().unwrap();
    scene.environment_map.as_mut().unwrap().texture = texture;
}
/// Things as they are in a home: a cloth, a varnished board with worked edges, a lamp and a
/// pane seen through a filter.
fn worn_surfaces() -> scene::Scene {
    let camera = lumen_rs::camera::Camera::new(
        Vec3::new(0.9, 0.75, 1.3),
        Vec3::new(0.0, 0.1, 0.0),
        40.0,
        1.5,
        0.0,
        1.5,
    );
    let mut s = scene::Scene::empty(camera);
    let mut cloth = Material::matte(Vec3::new(0.5, 0.35, 0.3));
    cloth.surface[0] = 0.9;
    cloth.finish = [0.35, 0.0, 0.0, 0.009];
    let mut board = Material::matte(Vec3::new(0.45, 0.3, 0.2));
    board.surface[0] = 0.25;
    board.finish = [0.0, 0.35, 0.0, 0.006];
    let mut pane = Material::thin_glass(1.7);
    pane.finish[2] = 0.7;
    let [cloth, board, pane] = [cloth, board, pane].map(|m| s.add_material(m));
    let lamp = s.add_material(Material::light(Vec3::splat(9.0)));
    let at = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
    s.add_box(at(-1.0, -0.1, -1.0), at(1.0, 0.0, 1.0), board);
    s.add_box(at(-0.5, 0.0, -0.3), at(-0.05, 0.25, 0.2), cloth);
    s.add_box(at(0.05, 0.0, -0.2), at(0.4, 0.04, 0.3), board);
    s.add_quad(at(-0.2, 0.0, 0.4), Vec3::X * 0.6, Vec3::Y * 0.4, pane);
    s.add_quad(at(-0.3, 1.2, -0.3), Vec3::X * 0.6, Vec3::Z * 0.6, lamp);
    lumen_rs::edges::mark(&mut s.primitives);
    s.finish().unwrap();
    s
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires a Metal GPU accessible to the test process"]
fn metal_wears_surfaces_as_the_cpu_does() {
    use lumen_rs::metal_backend::{MetalRenderer, MetalTuning};
    let worn = worn_surfaces();
    let mut plain = worn_surfaces();
    for material in &mut plain.materials {
        material.finish = [0.0; 4];
    }
    let cfg = RenderSettings {
        width: 96,
        height: 64,
        samples: 256,
        max_depth: 8,
        batch: 32,
        ..Default::default()
    };
    let metal = |s: &scene::Scene| {
        MetalRenderer::with_tuning(s, MetalTuning::default())
            .unwrap()
            .render(s.camera, cfg, &Default::default(), false, |_| {})
            .unwrap()
            .pixels
    };
    let error = |a: &[Vec3], b: &[Vec3]| {
        let total: f32 = a.iter().map(|p| p.element_sum()).sum();
        let pairs = a.iter().zip(b);
        pairs
            .map(|(a, b)| (*a - *b).abs().element_sum())
            .sum::<f32>()
            / total
    };
    let cpu = render::cpu(&worn, cfg).unwrap().pixels;
    let (gpu, before) = (metal(&worn), metal(&plain));
    let (same, changed) = (error(&cpu, &gpu), error(&before, &gpu));
    println!("CPU against Metal {same:.4}; worn against plain {changed:.4}");
    assert!(same < 0.02 && changed > 3.0 * same, "{same} {changed}");
    let production = lumen_rs::metal_backend::render(&worn, cfg).unwrap().pixels;
    let mean = |a: &[Vec3]| a.iter().map(|p| p.element_sum()).sum::<f32>();
    let ratio = mean(&production) / mean(&cpu);
    assert!((ratio - 1.0).abs() < 0.02, "{ratio}");
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires a Metal GPU accessible to the test process"]
fn metal_matches_cpu_statistics_and_batching() {
    for name in scene::PRESET_NAMES {
        let mut s = scene::preset(name, 1.5).unwrap();
        let behind_glass = name.starts_with("nantes");
        if behind_glass {
            replace_sun(&mut s);
        }
        let cfg = RenderSettings {
            width: 73,
            height: 47,
            samples: 64,
            // Production sees lights through panes without spending a bounce on each pane.
            // Only a generous limit lets the CPU follow the same light.
            max_depth: if behind_glass { 32 } else { 8 },
            batch: 8,
            ..Default::default()
        };
        let cpu = render::cpu(&s, cfg).unwrap();
        let gpu = lumen_rs::metal_backend::render(&s, cfg).unwrap();
        let reference = lumen_rs::metal_backend::MetalRenderer::with_tuning(
            &s,
            lumen_rs::metal_backend::MetalTuning::default(),
        )
        .unwrap()
        .render(s.camera, cfg, &Default::default(), false, |_| {})
        .unwrap();
        // Queued kernels accumulate the same samples, except for rounding, and for the
        // separate random stream of shadow rays inside media.
        let queued = lumen_rs::metal_backend::MetalRenderer::with_tuning(
            &s,
            lumen_rs::metal_backend::MetalTuning {
                split_geometry: true,
                bvh4: true,
                wavefront: true,
                ..Default::default()
            },
        )
        .unwrap()
        .render(s.camera, cfg, &Default::default(), false, |_| {})
        .unwrap();
        let total: f32 = reference.pixels.iter().map(|p| p.element_sum()).sum();
        let difference: f32 = queued
            .pixels
            .iter()
            .zip(&reference.pixels)
            .map(|(a, b)| (*a - *b).abs().element_sum())
            .sum();
        assert!(
            s.medium.is_some() || difference < 1e-3 * total,
            "Queued kernels changed {name} pixels by {}",
            difference / total
        );
        for tuning in [
            lumen_rs::metal_backend::MetalTuning {
                split_geometry: true,
                wide_bvh: true,
                command_window: 2,
                ..Default::default()
            },
            lumen_rs::metal_backend::MetalTuning {
                visibility_flags: true,
                split_geometry: true,
                compact_nodes: true,
                cached_bounds: true,
                command_window: 2,
                ..Default::default()
            },
        ] {
            let candidate = lumen_rs::metal_backend::MetalRenderer::with_tuning(&s, tuning)
                .unwrap()
                .render(s.camera, cfg, &Default::default(), false, |_| {})
                .unwrap();
            assert_eq!(
                candidate.pixels, reference.pixels,
                "Experimental traversal changed {name} pixels: {tuning:?}"
            );
        }
        let gpu2 =
            lumen_rs::metal_backend::render(&s, RenderSettings { batch: 32, ..cfg }).unwrap();
        let tiled =
            lumen_rs::metal_backend::render_progressive(&s, cfg, &Default::default(), |_| {})
                .unwrap();
        assert_eq!(gpu.stats.invalid_samples, 0);
        assert_eq!(gpu.pixels, gpu2.pixels);
        assert_eq!(gpu.pixels, tiled.pixels);
        let a: f32 = cpu
            .pixels
            .iter()
            .map(|c| lumen_rs::rng::luminance(*c))
            .sum();
        // The reference kernel draws the CPU's random numbers; at 64 samples, production
        // noise alone can exceed the tolerance in rooms lit by small windows.
        let b: f32 = reference
            .pixels
            .iter()
            .map(|c| lumen_rs::rng::luminance(*c))
            .sum();
        assert!((a - b).abs() / a < 0.10, "{name}: CPU {a}, Metal {b}");
        if behind_glass {
            let c: f32 = gpu
                .pixels
                .iter()
                .map(|c| lumen_rs::rng::luminance(*c))
                .sum();
            assert!((a - c).abs() / a < 0.03, "{name}: CPU {a}, production {c}");
        }
        println!("{name}: CPU luminance {a:.3}, Metal {b:.3}; batching exact");
    }
}

#[test]
fn closed_boxes_have_outward_normals_for_refraction() {
    let mut scene = scene::preset("studio", 1.0).unwrap();
    scene.primitives.clear();
    scene.add_box(-Vec3::ONE, Vec3::ONE, 0);
    scene.finish().unwrap();
    for axis in [Vec3::X, Vec3::Y, Vec3::Z, -Vec3::X, -Vec3::Y, -Vec3::Z] {
        let hit = scene
            .bvh
            .intersect(
                &scene.primitives,
                Ray {
                    origin: axis * 3.0,
                    direction: -axis,
                },
                100.0,
                false,
            )
            .unwrap();
        assert!(hit.front);
        assert!(hit.geometric.dot(axis) > 0.999);
    }
}

#[test]
fn progressive_tiles_match_offline_pixels_and_cover_partial_edges() {
    let scene = scene::preset("studio", 1.5).unwrap();
    let settings = RenderSettings {
        width: 73,
        height: 47,
        samples: 9,
        batch: 4,
        max_depth: 6,
        ..Default::default()
    };
    let offline = render::cpu(&scene, settings).unwrap();
    let mut updates = 0;
    let mut last_progress = 0.0;
    let progressive = lumen_rs::progressive::cpu(&scene, settings, &Default::default(), |update| {
        assert!(update.progress >= last_progress);
        assert_eq!(update.pixels.len(), update.tile.pixel_count());
        last_progress = update.progress;
        updates += 1;
    })
    .unwrap();
    assert_eq!(updates, 6);
    assert_eq!(last_progress, 1.0);
    assert_eq!(offline.pixels, progressive.pixels);
    assert_eq!(offline.samples, progressive.samples);
}

#[test]
fn progressive_cancellation_returns_a_valid_partial_film() {
    let scene = scene::preset("studio", 1.0).unwrap();
    let settings = RenderSettings {
        width: 128,
        height: 64,
        samples: 16,
        batch: 4,
        ..Default::default()
    };
    let control = lumen_rs::progressive::RenderControl::default();
    let result = lumen_rs::progressive::cpu(&scene, settings, &control, |_| {
        control
            .cancelled
            .store(true, std::sync::atomic::Ordering::Relaxed);
    })
    .unwrap();
    assert_eq!(
        result.samples.iter().map(|s| *s as u64).sum::<u64>(),
        64 * 64 * 4
    );
    assert!(result.pixels.iter().all(|pixel| pixel.is_finite()));
}

#[test]
fn texture_wrapping_and_bilinear_filtering_are_consistent() {
    let atlas = lumen_rs::texture::TextureAtlas::from_linear(
        2,
        2,
        vec![
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [1.0, 1.0, 1.0, 0.0],
        ],
    );
    assert_eq!(atlas.sample(0, Vec2::new(0.25, 0.75)), Vec3::X);
    assert_eq!(atlas.sample(0, Vec2::new(0.25, 0.25)), Vec3::Z);
    assert!((atlas.sample(0, Vec2::splat(0.5)) - Vec3::splat(0.5)).length() < 1e-6);
    assert_eq!(atlas.sample(0, Vec2::new(-0.75, 1.75)), Vec3::X);
}

#[test]
fn detailed_interior_loads_textures_and_has_finite_geometry() {
    let scene = scene::preset("interior", 1.5).unwrap();
    assert!(scene.textures.descriptors.len() >= 4);
    assert!(scene.primitives.len() > 40000);
    assert!(
        scene
            .primitives
            .iter()
            .all(|p| p.area().is_finite() && p.area() > 0.0)
    );
    let mut raised_pile_hits = 0;
    for x in 0..32 {
        for z in 0..32 {
            let ray = Ray {
                origin: Vec3::new(0.2 + x as f32 * 0.018, 0.1, -2.05 + z as f32 * 0.016),
                direction: -Vec3::Y,
            };
            let hit = scene.intersect(ray, 0.1, false).unwrap();
            assert!(hit.p.y < 0.051, "Boucle pile must not become tall spikes");
            raised_pile_hits += usize::from(hit.p.y > 0.036);
        }
    }
    assert!(
        raised_pile_hits > 20,
        "The open space between the table supports must retain full-height wool: {raised_pile_hits} raised hits"
    );
    let mut compressed_beads = 0;
    for primitive in &scene.primitives {
        if primitive.info[0] != 0 || scene.materials[primitive.info[1] as usize].detail[3] != -7.0 {
            continue;
        }
        let (lo, hi) = primitive.bounds();
        if lo.z > -1.403_161 || hi.z < -2.196_839 {
            continue;
        }
        for (left, right) in [(-0.299_217, -0.170_528), (1.170_528, 1.299_217)] {
            if lo.x <= right && hi.x >= left {
                assert!(hi.y < 0.036, "Compressed yarn must clear the table support");
                compressed_beads += 1;
            }
        }
    }
    assert!(compressed_beads > 100);
}

#[test]
fn absorption_matches_beer_lambert_through_a_closed_slab() {
    let mut scene = scene::preset("studio", 1.0).unwrap();
    scene.primitives.clear();
    scene.sky = Vec3::ONE;
    scene.horizon = Vec3::ONE;
    let absorption = Vec3::new(0.2, 0.5, 0.9);
    let material = scene.add_material(Material::glass(1.0, absorption));
    scene.add_box(-Vec3::ONE, Vec3::ONE, material);
    scene.finish().unwrap();
    let color = lumen_rs::integrator::trace(
        &scene,
        Ray {
            origin: Vec3::new(0.0, 0.0, 3.0),
            direction: -Vec3::Z,
        },
        &mut Rng::new(0, 0, 42),
        8,
    );
    assert!((color - (-absorption * 2.0).exp()).abs().max_element() < 3e-5);
}

#[test]
fn water_has_outward_boundaries_and_time_varying_surface() {
    let mut scene = scene::preset("studio", 1.0).unwrap();
    scene.primitives.clear();
    let water = scene.add_material(Material::glass(1.333, Vec3::splat(0.1)));
    let waves = scene::Waves {
        resolution: 16,
        ..Default::default()
    };
    scene
        .add_water(-Vec3::ONE, Vec3::ONE, water, waves)
        .unwrap();
    scene.finish().unwrap();
    for direction in [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z] {
        let hit = scene
            .bvh
            .intersect(
                &scene.primitives,
                Ray {
                    origin: direction * 3.0,
                    direction: -direction,
                },
                10.0,
                false,
            )
            .unwrap();
        assert!(hit.front);
        assert!(hit.geometric.dot(direction) > 0.95);
        let exit = scene
            .bvh
            .intersect(
                &scene.primitives,
                Ray {
                    origin: Vec3::ZERO,
                    direction,
                },
                10.0,
                false,
            )
            .unwrap();
        assert!(!exit.front);
    }
    let height = |scene: &scene::Scene| {
        scene
            .bvh
            .intersect(
                &scene.primitives,
                Ray {
                    origin: Vec3::new(0.31, 3.0, 0.13),
                    direction: -Vec3::Y,
                },
                10.0,
                false,
            )
            .unwrap()
            .p
            .y
    };
    let first = height(&scene);
    scene.primitives.clear();
    scene
        .add_water(
            -Vec3::ONE,
            Vec3::ONE,
            water,
            scene::Waves { time: 1.0, ..waves },
        )
        .unwrap();
    scene.finish().unwrap();
    assert!((first - height(&scene)).abs() > 0.0001);
    assert!(
        scene
            .add_water(
                -Vec3::ONE,
                Vec3::ONE,
                water,
                scene::Waves {
                    resolution: 0,
                    ..waves
                }
            )
            .is_err()
    );
}

#[test]
fn volume_tracking_matches_analytic_and_numerical_transmittance() {
    use lumen_rs::medium::Medium;
    let mut rng = Rng::new(0, 0, 917);
    let ray = Ray {
        origin: Vec3::new(0.1, 0.2, -2.0),
        direction: Vec3::Z,
    };
    let medium = Medium::new(-Vec3::ONE, Vec3::ONE, 0.7, Vec3::splat(0.8), 0.6, 0.0).unwrap();
    let expected = (-1.4f32).exp();
    assert!((medium.transmittance(ray, 10.0, &mut rng) - expected).abs() < 1e-6);
    let trials = 40000;
    let escapes = (0..trials)
        .filter(|_| medium.sample(ray, 10.0, &mut rng).is_none())
        .count();
    assert!((escapes as f32 / trials as f32 - expected).abs() < 0.012);
    let mean_cosine = (0..trials)
        .map(|_| medium.sample_phase(Vec3::Z, &mut rng).z)
        .sum::<f32>()
        / trials as f32;
    assert!((mean_cosine - 0.6).abs() < 0.012);
    let cloud = Medium::new(-Vec3::ONE, Vec3::ONE, 2.0, Vec3::ONE, 0.0, 2.0).unwrap();
    let steps = 4096;
    let optical_depth: f32 = (0..steps)
        .map(|step| {
            let density = cloud.density(ray.at(1.0 + (step as f32 + 0.5) * 2.0 / steps as f32));
            assert!((0.0..=1.0).contains(&density));
            density * 4.0 / steps as f32
        })
        .sum();
    let estimate = (0..trials)
        .map(|_| cloud.transmittance(ray, 10.0, &mut rng))
        .sum::<f32>()
        / trials as f32;
    assert!((estimate - (-optical_depth).exp()).abs() < 0.012);
    assert_eq!(std::mem::size_of::<Medium>(), 64);
}

#[test]
fn incense_tracking_matches_integrated_density_and_stays_bounded() {
    use lumen_rs::medium::Medium;
    let source = Vec3::new(0.2, 0.3, -0.1);
    let height = 0.78;
    let smoke = Medium::incense(source, height, 75.0).unwrap();
    assert!(Medium::incense(source, 0.0, 75.0).is_err());
    assert!(Medium::incense(source, height, f32::NAN).is_err());
    assert_eq!(smoke.density(source - Vec3::Y * 0.001), 0.0);
    assert_eq!(smoke.density(source + Vec3::Y * height), 0.0);
    assert_eq!(smoke.density(source + Vec3::X * height), 0.0);
    let mut rng = Rng::new(0, 0, 1928);
    for _ in 0..20000 {
        let p = source
            + Vec3::new(
                (rng.uniform() - 0.5) * 0.56,
                rng.uniform(),
                (rng.uniform() - 0.5) * 0.56,
            ) * height;
        assert!((0.0..=1.0).contains(&smoke.density(p)));
    }
    // Find the strongest horizontal chord at several heights independently of
    // the procedural centre line, then integrate its extinction numerically.
    for fraction in [0.02, 0.35, 0.70] {
        let length = height * 0.56;
        let steps = 2048;
        let integrate = |ray: Ray| -> f32 {
            (0..steps)
                .map(|i| smoke.density(ray.at((i as f32 + 0.5) * length / steps as f32)))
                .sum::<f32>()
                * 75.0
                * length
                / steps as f32
        };
        let (ray, depth) = (0..129)
            .map(|i| {
                let ray = Ray {
                    origin: source
                        + Vec3::new(-0.28 + i as f32 * 0.56 / 128.0, fraction, -0.28) * height,
                    direction: Vec3::Z,
                };
                (ray, integrate(ray))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        assert!(
            depth > 0.02,
            "The plume must have a continuous visible stem"
        );
        let expected = (-depth).exp();
        let trials = 20000;
        let estimate: f32 = (0..trials)
            .map(|_| smoke.transmittance(ray, length, &mut rng))
            .sum::<f32>()
            / trials as f32;
        let escapes = (0..trials)
            .filter(|_| smoke.sample(ray, length, &mut rng).is_none())
            .count() as f32
            / trials as f32;
        assert!((estimate - expected).abs() < 0.012);
        assert!((escapes - expected).abs() < 0.012);
    }
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires a Metal GPU accessible to the test process"]
fn metal_incense_attenuation_matches_cpu() {
    let mut s = scene::preset("studio", 1.5).unwrap();
    s.primitives.clear();
    s.sky = Vec3::ZERO;
    s.horizon = Vec3::ZERO;
    let light = s.add_material(Material::light(Vec3::ONE));
    s.add_quad(
        Vec3::new(-1.0, -1.0, -0.4),
        Vec3::X * 2.0,
        Vec3::Y * 2.0,
        light,
    );
    let mut smoke = lumen_rs::medium::Medium::incense(Vec3::ZERO, 0.78, 75.0).unwrap();
    // Absorption isolates the density field from phase and light sampling.
    smoke.scattering[..3].fill(0.0);
    s.medium = Some(smoke);
    s.camera = lumen_rs::camera::Camera::new(
        Vec3::new(0.02, 0.25, 0.5),
        Vec3::new(0.02, 0.25, 0.0),
        15.0,
        1.5,
        0.0,
        0.5,
    );
    s.finish().unwrap();
    let cfg = RenderSettings {
        width: 48,
        height: 32,
        samples: 512,
        max_depth: 2,
        ..Default::default()
    };
    let cpu = render::cpu(&s, cfg).unwrap();
    let gpu = lumen_rs::metal_backend::render(&s, cfg).unwrap();
    assert_eq!(gpu.stats.invalid_samples, 0);
    let cpu_loss: f32 = cpu.pixels.iter().map(|p| 1.0 - p.x).sum();
    let gpu_loss: f32 = gpu.pixels.iter().map(|p| 1.0 - p.x).sum();
    assert!(cpu_loss > 10.0);
    assert!((cpu_loss - gpu_loss).abs() / cpu_loss < 0.10);
    let error: f32 = cpu
        .pixels
        .iter()
        .zip(&gpu.pixels)
        .map(|(a, b)| (a.x - b.x).abs())
        .sum::<f32>()
        / cpu.pixels.len() as f32;
    assert!(
        error < 0.015,
        "Incense CPU/Metal mean absolute error: {error}"
    );
    println!("incense: CPU attenuation {cpu_loss:.3}, Metal {gpu_loss:.3}; MAE {error:.6}");
}

#[test]
fn small_obj_faces_survive_import_and_intersection() {
    let directory = std::env::temp_dir().join(format!("lumen-small-obj-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("tetrahedron.obj");
    std::fs::write(
        &path,
        "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 3 2\nf 1 2 4\nf 1 4 3\nf 2 3 4\n",
    )
    .unwrap();
    let mut s = scene::preset("studio", 1.0).unwrap();
    for scale in [0.00001, 0.0001, 0.001, 1.0] {
        s.primitives.clear();
        assert_eq!(
            s.import_obj(&path, Vec3::ZERO, scale, 0.0, None).unwrap(),
            4
        );
        s.finish().unwrap();
        let hit = s
            .intersect(
                Ray {
                    origin: Vec3::new(scale * 0.2, scale * 0.3, -1.0),
                    direction: Vec3::Z,
                },
                f32::INFINITY,
                false,
            )
            .unwrap();
        assert!(hit.front);
        assert!((hit.t - 1.0).abs() < 1e-6);
        assert_eq!(hit.geometric, -Vec3::Z);
        // A parallel ray must stay a miss even with a zero determinant scale.
        assert!(
            s.intersect(
                Ray {
                    origin: Vec3::new(0.0, 0.0, -1.0),
                    direction: Vec3::X
                },
                f32::INFINITY,
                false
            )
            .is_none()
        );
    }
    std::fs::remove_dir_all(directory).unwrap();
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires a Metal GPU accessible to the test process"]
fn metal_preserves_small_triangle_visibility() {
    let mut s = scene::preset("studio", 1.0).unwrap();
    s.primitives.clear();
    s.sky = Vec3::ZERO;
    s.horizon = Vec3::ZERO;
    let radiance = Vec3::new(3.0, 2.0, 1.0);
    let light = s.add_material(Material::light(radiance));
    s.add_quad(
        Vec3::new(-0.000004, -0.000004, 0.0),
        Vec3::X * 0.000008,
        Vec3::Y * 0.000008,
        light,
    );
    s.camera = lumen_rs::camera::Camera::new(Vec3::Z, Vec3::ZERO, 0.0002, 1.4, 0.0, 1.0);
    s.finish().unwrap();
    let cfg = RenderSettings {
        width: 7,
        height: 5,
        samples: 4,
        max_depth: 1,
        ..Default::default()
    };
    let cpu = render::cpu(&s, cfg).unwrap();
    let gpu = lumen_rs::metal_backend::render(&s, cfg).unwrap();
    assert!(cpu.pixels.iter().all(|&p| p == radiance));
    assert_eq!(cpu.pixels, gpu.pixels);
    assert_eq!(gpu.stats.invalid_samples, 0);
    for tuning in [
        lumen_rs::metal_backend::MetalTuning {
            split_geometry: true,
            wide_bvh: true,
            ..Default::default()
        },
        lumen_rs::metal_backend::MetalTuning {
            split_geometry: true,
            native_traversal: true,
            ..Default::default()
        },
    ] {
        let result = lumen_rs::metal_backend::MetalRenderer::with_tuning(&s, tuning)
            .unwrap()
            .render(s.camera, cfg, &Default::default(), false, |_| {})
            .unwrap();
        assert_eq!(
            cpu.pixels, result.pixels,
            "Tiny geometry changed: {tuning:?}"
        );
    }
}

#[test]
fn obj_textures_resolve_relative_to_nested_mtl_files() {
    let directory = std::env::temp_dir().join(format!("lumen-import-test-{}", std::process::id()));
    std::fs::create_dir_all(directory.join("materials")).unwrap();
    image::RgbImage::from_pixel(2, 2, image::Rgb([128, 64, 32]))
        .save(directory.join("materials/color.png"))
        .unwrap();
    std::fs::write(
        directory.join("materials/surface.mtl"),
        "newmtl oak\nKd 1 1 1\nmap_Kd color.png\n",
    )
    .unwrap();
    std::fs::write(directory.join("mesh.obj"),
        "mtllib materials/surface.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\nusemtl oak\nf 1/1 2/2 3/3\n").unwrap();
    let mut scene = scene::preset("studio", 1.0).unwrap();
    scene
        .import_obj(&directory.join("mesh.obj"), Vec3::ZERO, 1.0, 0.0, None)
        .unwrap();
    scene.finish().unwrap();
    assert_eq!(scene.textures.descriptors.len(), 1);
    let texel = scene.textures.sample(0, Vec2::ZERO);
    assert!((texel.x - 0.21586).abs() < 1e-4);
    assert!(
        scene
            .import_obj(&directory.join("mesh.obj"), Vec3::ZERO, 1.0, f32::NAN, None)
            .is_err()
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn pbr_maps_preserve_linear_values_and_mirrored_tangent_frames() {
    let directory = std::env::temp_dir().join(format!("lumen-pbr-test-{}", std::process::id()));
    std::fs::create_dir_all(directory.join("materials")).unwrap();
    image::RgbImage::from_pixel(2, 2, image::Rgb([192, 128, 238]))
        .save(directory.join("materials/normal.png"))
        .unwrap();
    image::RgbImage::from_pixel(2, 2, image::Rgb([128, 128, 128]))
        .save(directory.join("materials/rough.png"))
        .unwrap();
    std::fs::write(directory.join("materials/surface.mtl"), "newmtl cloth\nKd 1 1 1\nPr 0.8\nPm 0.5\nnorm normal.png\nmap_Pr rough.png\nmap_Pm rough.png\n").unwrap();
    std::fs::write(directory.join("mesh.obj"), "mtllib materials/surface.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\nusemtl cloth\nf 1/1 2/2 3/3\n").unwrap();
    let mut scene = scene::preset("studio", 1.0).unwrap();
    scene
        .import_obj(&directory.join("mesh.obj"), Vec3::ZERO, 1.0, 0.0, None)
        .unwrap();
    scene.textures.decode_pending().unwrap();
    let primitive = scene.primitives.len() - 1;
    let material = scene.primitives[primitive].info[1] as usize;
    let hit = lumen_rs::geometry::Hit {
        t: 1.0,
        p: Vec3::new(0.2, 0.2, 0.0),
        normal: Vec3::Z,
        geometric: Vec3::Z,
        uv: Vec2::splat(0.2),
        front: true,
        primitive,
        material,
    };
    let (mapped, normal) = scene.surface_shading(&hit, Vec3::Z);
    assert!((mapped.surface[0] - 0.8 * 128.0 / 255.0).abs() < 1e-6);
    assert!((mapped.surface[1] - 0.5 * 128.0 / 255.0).abs() < 1e-6);
    assert!(normal.x > 0.4 && normal.z > 0.7);
    scene.primitives[primitive].uv01[2] = -1.0;
    let (_, mirrored) = scene.surface_shading(&hit, Vec3::Z);
    assert!((mirrored.x + normal.x).abs() < 1e-5);
    assert!((mirrored.z - normal.z).abs() < 1e-5);
    scene.primitives[primitive].uv01 = [0.0; 4];
    scene.primitives[primitive].uv2 = [0.0; 4];
    assert_eq!(scene.surface_shading(&hit, Vec3::Z).1, Vec3::Z);
    scene.materials[material].maps[0] = u32::MAX;
    assert!(scene.finish().is_err());
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn alpha_cutouts_reject_camera_and_shadow_hits_without_hiding_the_back_surface() {
    let mut scene = scene::preset("studio", 1.0).unwrap();
    scene.primitives.clear();
    scene.materials.clear();
    scene.textures = lumen_rs::texture::TextureAtlas::from_linear(2, 1, vec![[0.0; 4], [1.0; 4]]);
    let background = scene.add_material(Material::matte(Vec3::ONE));
    let mut mask = Material::matte(Vec3::ONE);
    mask.maps[3] = 1;
    mask.detail[3] = 1.0;
    let masked = scene.add_material(mask);
    // Back triangles precede the cutout, so a rejected nearer candidate must retain the accepted hit.
    scene.add_quad(
        Vec3::new(-1.0, -1.0, -1.0),
        Vec3::X * 2.0,
        Vec3::Y * 2.0,
        background,
    );
    scene.add_quad(
        Vec3::new(-1.0, -1.0, 0.0),
        Vec3::X * 2.0,
        Vec3::Y * 2.0,
        masked,
    );
    scene.finish().unwrap();
    let ray = |x| Ray {
        origin: Vec3::new(x, 0.0, 1.0),
        direction: -Vec3::Z,
    };
    assert_eq!(
        scene
            .intersect(ray(-0.5), f32::INFINITY, false)
            .unwrap()
            .material,
        background
    );
    assert_eq!(
        scene
            .intersect(ray(0.5), f32::INFINITY, false)
            .unwrap()
            .material,
        masked
    );
    assert!(scene.intersect(ray(-0.5), 1.5, true).is_none());
    assert!(scene.intersect(ray(0.5), 1.5, true).is_some());
}

#[test]
fn night_interior_uses_bulbs_without_daylight_emitters() {
    let scene = scene::preset("interior-night", 16.0 / 9.0).unwrap();
    assert!(scene.sky.max_element() < 0.02);
    let mut pendant = false;
    let mut arc_lamp = false;
    let mut table_lamp = false;
    let mut bulb_lo = Vec3::splat(f32::INFINITY);
    let mut bulb_hi = Vec3::splat(f32::NEG_INFINITY);
    for primitive in &scene.primitives {
        let (lo, hi) = primitive.bounds();
        if scene.materials[primitive.info[1] as usize].is_thin_glass()
            && ((lo + hi) * 0.5 - Vec3::new(0.2, 2.533, -1.35)).length() < 0.05
        {
            bulb_lo = bulb_lo.min(lo);
            bulb_hi = bulb_hi.max(hi);
        }
    }
    assert!(
        (0.079..0.081).contains(&(bulb_hi.x - bulb_lo.x)),
        "Preserve the full-size bulb envelope"
    );
    let mut street_lamps = 0;
    let mut exterior_ceiling_lights = 0;
    for light in &scene.lights {
        let primitive = &scene.primitives[light.primitive as usize];
        let (lo, hi) = primitive.bounds();
        let center = (lo + hi) * 0.5;
        let power = Vec3::from_array(
            scene.materials[primitive.info[1] as usize].emission[..3]
                .try_into()
                .unwrap(),
        );
        if center.x < -15.4 && primitive.info[0] == 1 {
            exterior_ceiling_lights += 1;
            assert!(
                scene
                    .intersect(
                        Ray {
                            origin: center - Vec3::Y * 0.002,
                            direction: -Vec3::Y,
                        },
                        0.3,
                        false,
                    )
                    .is_none(),
                "Apartment ceiling lights must have clear space beneath them: {center}"
            );
        }
        if (-9.0..-7.0).contains(&center.x) && center.y > 4.0 {
            assert!(
                power.max_element() <= 0.7,
                "Daylight must not leak into the night preset"
            );
        }
        pendant |=
            (center - Vec3::new(0.2, 2.50, -1.35)).length() < 0.1 && power.max_element() > 100.0;
        arc_lamp |= (center - Vec3::new(2.423, 1.777, -3.503)).length() < 0.1
            && power.max_element() > 100.0;
        table_lamp |=
            (center - Vec3::new(4.03, 1.059, -0.70)).length() < 0.04 && power.max_element() > 100.0;
        if center.x < -5.0 && center.y < 0.0 && power.max_element() > 100.0 {
            street_lamps += 1;
            let origin = Vec3::from_array(scene.camera.origin[..3].try_into().unwrap());
            let direction = (center - origin).normalize();
            let vector = |v: [f32; 4]| Vec3::from_array(v[..3].try_into().unwrap());
            let forward = direction.dot(vector(scene.camera.forward));
            let horizontal = direction.dot(vector(scene.camera.right));
            let vertical = direction.dot(vector(scene.camera.up));
            if forward > 0.0
                && horizontal.abs() <= forward * scene.camera.right[3]
                && vertical.abs() <= forward * scene.camera.up[3]
            {
                assert_eq!(
                    scene.shadow_transmittance(
                        Ray { origin, direction },
                        origin.distance(center) - 0.1
                    ),
                    0.0,
                    "Street luminaires inside the camera frustum must be occluded: {center}"
                );
            }
        }
    }
    assert!(
        pendant && arc_lamp && table_lamp,
        "All three bulb emitters must illuminate the night scene"
    );
    assert_eq!(
        street_lamps, 7,
        "The street must have working public lighting"
    );
    assert!(exterior_ceiling_lights > 0);
}

#[test]
fn thin_diffuse_shade_transmits_constant_radiance_from_either_side() {
    use lumen_rs::integrator::trace;
    let tint = Vec3::new(0.62, 0.71, 0.83);
    let mut scene = scene::preset("studio", 1.0).unwrap();
    scene.primitives.clear();
    scene.sky = Vec3::ONE;
    scene.horizon = Vec3::ONE;
    let shade = scene.add_material(Material::matte(tint).translucent(1.0));
    scene.add_quad(
        Vec3::new(-10.0, -10.0, 0.0),
        Vec3::X * 20.0,
        Vec3::Y * 20.0,
        shade,
    );
    scene.finish().unwrap();
    for side in [-1.0, 1.0] {
        for sample in 0..256 {
            let ray = Ray {
                origin: Vec3::Z * side,
                direction: -Vec3::Z * side,
            };
            let result = trace(&scene, ray, &mut Rng::new(0, sample, 42), 2);
            assert!((result - tint).abs().max_element() < 1e-5);
        }
    }
}

#[test]
fn thin_glass_shadows_accumulate_fresnel_losses_and_stop_at_opaque_geometry() {
    let mut scene = scene::preset("studio", 1.0).unwrap();
    scene.primitives.clear();
    let glass = scene.add_material(Material::thin_glass(1.5));
    for z in [0.0, 1.0] {
        scene.add_quad(
            Vec3::new(-2.0, -2.0, z),
            Vec3::X * 4.0,
            Vec3::Y * 4.0,
            glass,
        );
    }
    scene.finish().unwrap();
    let ray = Ray {
        origin: Vec3::new(0.2, 0.1, -1.0),
        direction: Vec3::Z,
    };
    let expected = (0.96_f32 / 1.04).powi(2);
    assert!((scene.shadow_transmittance(ray, 4.0) - expected).abs() < 1e-6);
    assert!(scene.intersect(ray, 4.0, false).is_some());
    let opaque = scene.add_material(Material::matte(Vec3::ONE));
    scene.add_quad(
        Vec3::new(-2.0, -2.0, 2.0),
        Vec3::X * 4.0,
        Vec3::Y * 4.0,
        opaque,
    );
    scene.finish().unwrap();
    assert_eq!(scene.shadow_transmittance(ray, 4.0), 0.0);
}

#[test]
fn thin_glass_light_connections_agree_with_pure_path_sampling() {
    let mut scene = scene::preset("studio", 1.0).unwrap();
    scene.primitives.clear();
    scene.sky = Vec3::ZERO;
    scene.horizon = Vec3::ZERO;
    let diffuse = scene.add_material(Material::matte(Vec3::splat(0.7)));
    let glass = scene.add_material(Material::thin_glass(1.52));
    let light = scene.add_material(Material::light(Vec3::splat(10.0)));
    for (z, material) in [(0.0, diffuse), (1.0, glass), (2.0, light)] {
        scene.add_quad(
            Vec3::new(-10.0, -10.0, z),
            Vec3::X * 20.0,
            Vec3::Y * 20.0,
            material,
        );
    }
    scene.finish().unwrap();
    let estimate = |scene: &scene::Scene| {
        let mut sum = 0.0;
        for sample in 0..32768 {
            let ray = Ray {
                origin: Vec3::new(0.2, 0.1, 0.5),
                direction: -Vec3::Z,
            };
            sum +=
                lumen_rs::integrator::trace(scene, ray, &mut Rng::new(0, sample, 42), 12).x as f64;
        }
        sum / 32768.0
    };
    let with_connections = estimate(&scene);
    scene.lights.clear();
    for primitive in &mut scene.primitives {
        primitive.info[2] = 0;
    }
    let pure_sampling = estimate(&scene);
    assert!(pure_sampling > 1.0);
    assert!(
        (with_connections - pure_sampling).abs() / pure_sampling < 0.03,
        "Thin-glass MIS mismatch: connections {with_connections}, pure paths {pure_sampling}"
    );
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires a Metal GPU accessible to the test process"]
fn metal_offline_tiles_cover_odd_film_edges() {
    let scene = scene::preset("studio", 277.0 / 71.0).unwrap();
    let settings = RenderSettings {
        width: 277,
        height: 71,
        samples: 17,
        batch: 32,
        max_depth: 5,
        ..Default::default()
    };
    let offline = lumen_rs::metal_backend::render(&scene, settings).unwrap();
    let progressive = lumen_rs::metal_backend::render_progressive(
        &scene,
        RenderSettings {
            batch: 3,
            ..settings
        },
        &Default::default(),
        |_| {},
    )
    .unwrap();
    assert!(offline.samples.iter().all(|&count| count == 17));
    assert_eq!(offline.stats.invalid_samples, 0);
    assert_eq!(offline.pixels, progressive.pixels);
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires a Metal GPU accessible to the test process"]
fn metal_adaptive_sampling_is_batch_invariant() {
    let scene = scene::preset("studio", 129.0 / 65.0).unwrap();
    let settings = RenderSettings {
        width: 129,
        height: 65,
        samples: 64,
        batch: 1,
        min_samples: 16,
        adaptive: 0.2,
        max_depth: 8,
        ..Default::default()
    };
    let single = lumen_rs::metal_backend::render(&scene, settings).unwrap();
    let batched = lumen_rs::metal_backend::render(
        &scene,
        RenderSettings {
            batch: 16,
            ..settings
        },
    )
    .unwrap();
    assert!(single.samples.iter().any(|&count| count < settings.samples));
    assert!(
        single
            .samples
            .iter()
            .all(|&count| count >= settings.min_samples)
    );
    assert_eq!(single.samples, batched.samples);
    assert_eq!(single.pixels, batched.pixels);
    assert_eq!(single.stats.invalid_samples, 0);
    assert_eq!(batched.stats.invalid_samples, 0);
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires a native Metal device"]
fn metal_resident_camera_reset_preserves_final_pixels() {
    use lumen_rs::{
        metal_backend::{MetalRenderer, MetalTuning},
        progressive::RenderControl,
    };
    let scene = lumen_rs::scene::preset("studio", 1.5).unwrap();
    let control = RenderControl::default();
    let settings = lumen_rs::render::RenderSettings {
        width: 48,
        height: 32,
        samples: 32,
        max_depth: 16,
        ..Default::default()
    };
    let production = lumen_rs::metal_backend::render(&scene, settings).unwrap();
    let reference = MetalRenderer::with_tuning(&scene, MetalTuning::default())
        .unwrap()
        .render(scene.camera, settings, &control, false, |_| {})
        .unwrap();
    for tuning in [
        MetalTuning::production(),
        MetalTuning::default(),
        MetalTuning {
            split_geometry: true,
            compact_nodes: true,
            cached_bounds: true,
            ..Default::default()
        },
        MetalTuning {
            split_geometry: true,
            wide_bvh: true,
            ..Default::default()
        },
        MetalTuning {
            split_geometry: true,
            compact_nodes: true,
            cached_bounds: true,
            command_window: 2,
            ..Default::default()
        },
        MetalTuning {
            compact_geometry: true,
            ..Default::default()
        },
        MetalTuning {
            specialize_scene: true,
            compact_stack: true,
            compact_geometry: false,
            threadgroup_limit: 128,
            ..Default::default()
        },
        MetalTuning {
            specialize_scene: true,
            compact_stack: true,
            compact_geometry: false,
            threadgroup_limit: 64,
            ..Default::default()
        },
    ] {
        let mut renderer = MetalRenderer::with_tuning(&scene, tuning).unwrap();
        let gpu_preview = renderer
            .preview(scene.camera, 48, 32, &control)
            .unwrap()
            .unwrap();
        let cpu_preview =
            lumen_rs::navigation::preview_cpu(&scene, scene.camera, 48, 32, &control).unwrap();
        let mean_error = gpu_preview
            .iter()
            .zip(&cpu_preview)
            .map(|(a, b)| (*a - *b).abs().max_element())
            .sum::<f32>()
            / gpu_preview.len() as f32;
        assert!(
            mean_error < 0.0001,
            "Preview CPU/Metal mismatch: {mean_error}"
        );
        let mut moved = scene.camera;
        moved.origin[0] += 0.4;
        renderer
            .render(moved, settings, &control, false, |_| {})
            .unwrap();
        let restored = renderer
            .render(scene.camera, settings, &control, false, |_| {})
            .unwrap();
        // Production samples differently from the reference kernel: compare it with itself.
        let baseline = if tuning.wavefront {
            &production
        } else {
            &reference
        };
        assert_eq!(
            restored.pixels, baseline.pixels,
            "Camera reset or compiler variant changed final pixels: {tuning:?}"
        );
        assert_eq!(restored.samples, baseline.samples);
    }
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires a native Metal device"]
fn metal_point_preview_preserves_depth_and_camera_orientation() {
    use lumen_rs::{
        camera::Camera,
        metal_points::PointRenderer,
        point_cloud::{Point, PointCloud},
    };
    let cloud = PointCloud {
        points: vec![
            Point {
                position: [0.0, 0.0, 0.0, 1.0],
                color: [1.0, 0.0, 0.0, 1.0],
            },
            Point {
                position: [0.0, 0.0, -1.0, 1.0],
                color: [0.0, 0.0, 1.0, 1.0],
            },
            Point {
                position: [0.0, 0.0, 4.0, 1.0],
                color: [0.0, 1.0, 0.0, 1.0],
            },
        ],
    };
    let camera = Camera::new(
        glam::Vec3::new(0.0, 0.0, 3.0),
        glam::Vec3::ZERO,
        60.0,
        1.0,
        0.0,
        3.0,
    );
    let mut renderer = PointRenderer::new(&cloud).unwrap();
    let pixels = renderer.render(camera, 65, 65, 3).unwrap();
    let center = pixels[32 * 65 + 32];
    assert!(
        (center >> 16) > 150 && (center & 0xffff) == 0,
        "Front point must occlude the rear point: {center:06x}"
    );
    assert_eq!(pixels[0], 0x101921);
    let mut moved = camera;
    moved.origin[0] += 0.3;
    assert_ne!(pixels, renderer.render(moved, 65, 65, 3).unwrap());
    assert_eq!(pixels, renderer.render(camera, 65, 65, 3).unwrap());
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires a native Metal device"]
fn metal_queued_cancellation_drains_before_camera_reset() {
    use lumen_rs::{metal_backend::MetalRenderer, progressive::RenderControl};
    use std::sync::atomic::Ordering;
    let scene = scene::preset("studio", 1.5).unwrap();
    let settings = RenderSettings {
        width: 259,
        height: 133,
        samples: 8,
        max_depth: 8,
        ..Default::default()
    };
    let control = RenderControl {
        discard_cancelled: true,
        ..Default::default()
    };
    let mut renderer = MetalRenderer::new(&scene).unwrap();
    let cancelled = renderer.render(scene.camera, settings, &control, true, |_| {
        control.cancelled.store(true, Ordering::Relaxed);
    });
    assert!(cancelled.is_err());
    control.cancelled.store(false, Ordering::Relaxed);
    let recovered = renderer
        .render(scene.camera, settings, &control, true, |_| {})
        .unwrap();
    let reference = MetalRenderer::new(&scene)
        .unwrap()
        .render(scene.camera, settings, &control, false, |_| {})
        .unwrap();
    assert_eq!(recovered.pixels, reference.pixels);
    assert_eq!(recovered.samples, reference.samples);
    assert_eq!(recovered.stats.invalid_samples, 0);
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires a native Metal device"]
fn metal_dense_records_and_pixel_order_preserve_odd_tiles() {
    use lumen_rs::{
        metal_backend::{MetalRenderer, MetalTuning},
        progressive::RenderControl,
    };
    let scene = scene::preset("studio", 259.0 / 257.0).unwrap();
    let control = RenderControl::default();
    let settings = RenderSettings {
        width: 259,
        height: 257,
        samples: 8,
        max_depth: 50,
        ..Default::default()
    };
    let previous = MetalTuning {
        split_geometry: true,
        compact_nodes: true,
        cached_bounds: true,
        command_window: 2,
        ..Default::default()
    };
    let mut reference = MetalRenderer::with_tuning(&scene, previous).unwrap();
    let expected = reference
        .render(scene.camera, settings, &control, false, |_| {})
        .unwrap();
    let expected_preview = reference
        .preview(scene.camera, settings.width, settings.height, &control)
        .unwrap();
    let dense_morton = MetalTuning {
        dense_geometry: true,
        dense_attributes: true,
        morton_order: true,
        ..previous
    };
    for tuning in [
        MetalTuning {
            dense_geometry: true,
            ..previous
        },
        MetalTuning {
            simd_groups: 2,
            ..dense_morton
        },
        MetalTuning {
            simd_groups: 8,
            ..dense_morton
        },
    ] {
        let mut candidate = MetalRenderer::with_tuning(&scene, tuning).unwrap();
        assert_eq!(
            candidate
                .preview(scene.camera, settings.width, settings.height, &control)
                .unwrap(),
            expected_preview
        );
        for progressive in [false, true] {
            let actual = candidate
                .render(scene.camera, settings, &control, progressive, |_| {})
                .unwrap();
            assert_eq!(
                actual.pixels, expected.pixels,
                "Layout/order changed pixels: {tuning:?}"
            );
            assert_eq!(actual.samples, expected.samples);
            assert_eq!(actual.stats.invalid_samples, 0);
        }
        assert!(candidate.scene_buffer_bytes() < reference.scene_buffer_bytes());
    }
}

/// An index-matched vessel isolates volume transport from Fresnel probabilities.
fn particle_vessel(albedo: Vec3) -> scene::Scene {
    use lumen_rs::{camera::Camera, medium::Medium};
    let mut s = scene::preset("studio", 1.5).unwrap();
    s.primitives.clear();
    s.environment_map = None;
    s.camera = Camera::new(Vec3::new(0.0, 0.0, -3.0), Vec3::ZERO, 18.0, 1.5, 0.0, 3.0);
    s.materials.clear();
    s.sky = Vec3::ZERO;
    s.horizon = Vec3::ZERO;
    let water = s.add_material(Material::glass(1.0, Vec3::new(0.2, 0.4, 0.7)));
    s.add_box(-Vec3::ONE, Vec3::ONE, water);
    let light = s.add_material(Material::light(Vec3::ONE));
    s.add_quad(
        Vec3::new(-5.0, -5.0, 2.0),
        Vec3::X * 10.0,
        Vec3::Y * 10.0,
        light,
    );
    // Deliberately oversize the bounds: only the dielectric interior may scatter.
    s.medium = Some(
        Medium::new(Vec3::splat(-4.0), Vec3::splat(4.0), 0.6, albedo, 0.4, 0.0)
            .unwrap()
            .in_dielectric(water)
            .unwrap(),
    );
    s.finish().unwrap();
    s
}

#[test]
fn dielectric_particles_preserve_beer_absorption_and_do_not_fog_the_air() {
    let s = particle_vessel(Vec3::ZERO);
    let ray = Ray {
        origin: Vec3::new(0.0, 0.0, -3.0),
        direction: Vec3::Z,
    };
    let trials = 60_000;
    let estimate = (0..trials)
        .map(|i| lumen_rs::integrator::trace(&s, ray, &mut Rng::new(i, 0, 771), 8))
        .sum::<Vec3>()
        / trials as f32;
    let expected = (-2.0 * Vec3::new(0.8, 1.0, 1.3)).exp();
    assert!(
        (estimate - expected).abs().max_element() < 0.009,
        "Combined dissolved/particle absorption: {estimate:?}, expected {expected:?}"
    );
    let air_ray = Ray {
        origin: Vec3::new(2.0, 0.0, -3.0),
        ..ray
    };
    for i in 0..100 {
        let value = lumen_rs::integrator::trace(&s, air_ray, &mut Rng::new(i, 0, 8), 8);
        assert_eq!(
            value,
            Vec3::ONE,
            "Bound particles must not affect air paths"
        );
    }
    let mut invalid = s;
    invalid.medium.as_mut().unwrap().parameters[3] = 2.0; // Emissive material, not glass.
    assert!(invalid.finish().is_err());
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires a Metal GPU accessible to the test process"]
fn metal_dielectric_particles_match_cpu_transport() {
    for (albedo, ior, suspension) in [
        (Vec3::ZERO, 1.0, false),
        (Vec3::splat(0.98), 1.0, false),
        (Vec3::splat(0.98), 1.333, false),
        (Vec3::ZERO, 1.333, true),
        (Vec3::splat(0.98), 1.333, true),
    ] {
        let mut s = particle_vessel(albedo);
        s.materials[0].surface[3] = ior;
        if suspension {
            s.medium = Some(s.medium.unwrap().with_suspension(0.008, 0.25).unwrap());
        }
        s.finish().unwrap();
        let cfg = RenderSettings {
            width: 48,
            height: 32,
            samples: 1024,
            max_depth: 12,
            ..Default::default()
        };
        let cpu = render::cpu(&s, cfg).unwrap();
        let gpu = lumen_rs::metal_backend::render(&s, cfg).unwrap();
        assert_eq!(gpu.stats.invalid_samples, 0);
        let mean = |pixels: &[Vec3]| pixels.iter().copied().sum::<Vec3>() / pixels.len() as f32;
        let a = mean(&cpu.pixels);
        let b = mean(&gpu.pixels);
        assert!(a.min_element() > 0.01 && a.max_element() < 0.85);
        assert!(
            ((a - b).abs() / a).max_element() < 0.04,
            "Underwater CPU {a:?}, Metal {b:?}, albedo {albedo:?}"
        );
        let error = cpu
            .pixels
            .iter()
            .zip(&gpu.pixels)
            .map(|(a, b)| (*a - *b).abs().max_element())
            .sum::<f32>()
            / cpu.pixels.len() as f32;
        assert!(error < 0.025, "Underwater transport MAE {error}");
        println!(
            "underwater albedo {albedo:?}, suspension {suspension}: CPU {a:?}, Metal {b:?}, MAE {error:.6}"
        );
    }
}

#[test]
fn suspended_particle_tracking_matches_integrated_density() {
    use lumen_rs::medium::Medium;
    let base = Medium::new(-Vec3::ONE, Vec3::ONE, 0.75, Vec3::splat(0.98), 0.65, 0.0).unwrap();
    let ray = Ray {
        origin: Vec3::new(0.137, -0.243, -2.0),
        direction: Vec3::Z,
    };
    let n = 60_000;
    for contrast in [0.0, 0.25, 1.0] {
        let medium = base.with_suspension(0.008, contrast).unwrap();
        let steps = 20_000;
        let density_integral: f32 = (0..steps)
            .map(|i| {
                let d = medium.density(ray.at(1.0 + 2.0 * (i as f32 + 0.5) / steps as f32));
                assert!((1.0 - contrast..=1.0).contains(&d));
                d * 2.0 / steps as f32
            })
            .sum();
        let expected = (-0.75 * density_integral).exp();
        let mut rng = Rng::new(93, 0, 872);
        let estimate = (0..n)
            .map(|_| medium.transmittance(ray, 4.0, &mut rng))
            .sum::<f32>()
            / n as f32;
        let escape = (0..n)
            .filter(|_| medium.sample(ray, 4.0, &mut rng).is_none())
            .count() as f32
            / n as f32;
        assert!(
            (estimate - expected).abs() < 0.005,
            "Residual tracking: {estimate}, integral: {expected}"
        );
        assert!(
            (escape - expected).abs() < 0.009,
            "Collision sampling: {escape}, integral: {expected}"
        );
        assert_eq!(medium.in_dielectric(7).unwrap().parameters[3], 8.0);
    }
    for length in [0.0, -1.0, f32::NAN] {
        assert!(base.with_suspension(length, 0.25).is_err());
    }
    for contrast in [-0.1, 1.1, f32::NAN] {
        assert!(base.with_suspension(0.008, contrast).is_err());
    }
}

/// The CPU never aims at the environment, so it checks the sun, sky, window and lamp
/// sampling of Metal independently.
#[cfg(target_os = "macos")]
/// A ball made of flat facets whose vertex normals describe the sphere they stand for.
fn faceted_ball(center: Vec3, radius: f32, material: usize) -> Vec<Primitive> {
    let (rings, sectors) = (10, 20);
    let at = |ring: usize, sector: usize| {
        let polar = std::f32::consts::PI * ring as f32 / rings as f32;
        let turn = std::f32::consts::TAU * sector as f32 / sectors as f32;
        Vec3::new(
            polar.sin() * turn.cos(),
            polar.cos(),
            polar.sin() * turn.sin(),
        )
    };
    let mut faces = Vec::new();
    for ring in 0..rings {
        for sector in 0..sectors {
            let [a, b, c, d] = [(0, 0), (1, 0), (1, 1), (0, 1)]
                .map(|(down, along)| at(ring + down, sector + along));
            for normals in [[a, c, b], [a, d, c]] {
                let points = normals.map(|n| center + n * radius);
                let area = (points[1] - points[0]).cross(points[2] - points[0]);
                if area.length() > 1e-6 {
                    let uv = [Vec2::ZERO; 3];
                    faces.push(Primitive::triangle(points, Some(normals), uv, material));
                }
            }
        }
    }
    faces
}

#[test]
fn facets_of_a_curved_surface_do_not_shadow_each_other() {
    let mut scene = scene::preset("studio", 1.0).unwrap();
    scene.primitives = faceted_ball(Vec3::ZERO, 0.3, 0);
    scene.finish().unwrap();
    let sun = Vec3::new(1.0, 0.7, 0.4).normalize();
    let (mut lit, mut blocked) = (0, 0);
    for i in 0..2000 {
        // Directions spread evenly over the sphere, seen from outside.
        let y = 1.0 - (2 * i + 1) as f32 / 2000.0;
        let turn = i as f32 * 2.399_963;
        let around = (1.0 - y * y).sqrt();
        let out = Vec3::new(around * turn.cos(), y, around * turn.sin());
        let look = Ray {
            origin: out,
            direction: -out,
        };
        let hit = scene.intersect(look, 10.0, false).unwrap();
        if hit.normal.dot(sun) < 0.02 {
            continue;
        }
        lit += 1;
        let sees_sun = |from: Vec3| {
            let origin = lumen_rs::geometry::offset(from, hit.geometric, hit.geometric);
            let ray = Ray {
                origin,
                direction: sun,
            };
            scene.intersect(ray, 10.0, true).is_none()
        };
        blocked += usize::from(!sees_sun(hit.p));
        let from = scene.primitives[hit.primitive]
            .curved(&hit)
            .map_or(hit.p, |(from, _)| from);
        assert!(from.length() >= hit.p.length() && from.length() < 0.31);
        assert!(sees_sun(from), "a facet shadows the lit side at {out}");
    }
    // The flat facets alone do shadow each other, or this test would prove nothing.
    assert!(lit > 900 && blocked > 5, "{lit} lit, {blocked} blocked");
    let flat = Primitive::triangle([Vec3::ZERO, Vec3::X, Vec3::Z], None, [Vec2::ZERO; 3], 0);
    let above = Ray {
        origin: Vec3::new(0.2, 1.0, 0.2),
        direction: -Vec3::Y,
    };
    let hit = flat.intersect(above, 10.0, 0).unwrap();
    assert!(flat.curved(&hit).is_none());
}

#[test]
#[ignore = "requires a native Metal device"]
fn metal_guided_light_sampling_matches_unguided_cpu() {
    use lumen_rs::metal_backend::{MetalRenderer, MetalTuning};
    let mut scene = scene::preset("studio", 1.5).unwrap();
    scene.primitives.clear();
    scene.materials.clear();
    scene.medium = None;
    // A small sun in a dim sky, turned, tilted and faded at the horizon.
    let (width, height) = (64u32, 32u32);
    let sky = (0..width * height)
        .map(|i| {
            let (x, y) = (i % width, i / width);
            if (20..24).contains(&x) && (8..11).contains(&y) {
                [90.0, 80.0, 60.0, 0.0]
            } else {
                [0.2, 0.3, 0.1 + x as f32 / 128.0, 0.0]
            }
        })
        .collect();
    scene.textures = lumen_rs::texture::TextureAtlas::from_linear(width, height, sky);
    scene.environment_map = Some(scene::EnvironmentMap {
        texture: 0,
        intensity: 0.8,
        rotation: 0.6,
        horizon_fade: 0.2,
        orientation: glam::Quat::from_rotation_x(0.3),
    });
    let white = scene.add_material(Material::matte(Vec3::splat(0.7)));
    let mut polished = Material::matte(Vec3::new(0.6, 0.4, 0.3));
    polished.surface[0] = 0.3;
    let polished = scene.add_material(polished);
    let pane = scene.add_material(Material::thin_glass(1.5));
    let panel = scene.add_material(Material::light(Vec3::new(3.0, 2.5, 2.0)));
    let bulb = scene.add_material(Material::light(Vec3::splat(20.0)));
    // An open box: floor, back and side walls, a glazed front, and a large panel behind
    // the wall that power-based selection would keep choosing in vain.
    let (x, y, z) = (Vec3::X, Vec3::Y, Vec3::Z);
    scene.add_quad(-2.0 * x - 2.0 * z, 4.0 * z, 4.0 * x, white);
    scene.add_quad(-2.0 * x - 2.0 * z, 4.0 * x, 2.5 * y, white);
    scene.add_quad(-2.0 * x + 2.0 * z, -4.0 * z, 2.5 * y, polished);
    scene.add_quad(-2.0 * x + 2.0 * z, 4.0 * x, 2.5 * y, pane);
    scene.add_quad(-4.0 * x - 3.0 * z, 8.0 * x, 4.0 * y, panel);
    scene.add_quad(-0.5 * x + 2.2 * y - 0.5 * z, x, z, panel);
    scene.add_sphere(Vec3::new(1.2, 0.8, -0.6), 0.1, bulb);
    scene.add_sphere(Vec3::new(-0.8, 0.5, 0.0), 0.5, polished);
    let ball = faceted_ball(Vec3::new(0.5, 0.35, 0.8), 0.35, white);
    scene.primitives.extend(ball);
    scene.camera = lumen_rs::camera::Camera::new(
        Vec3::new(1.0, 1.6, 5.0),
        Vec3::new(0.0, 0.8, 0.0),
        50.0,
        1.5,
        0.0,
        5.0,
    );
    scene.finish().unwrap();
    let settings = RenderSettings {
        width: 48,
        height: 32,
        samples: 4096,
        max_depth: 12,
        ..Default::default()
    };
    // Mean and standard error over independent seeds, for the image and its quadrants.
    let areas = |pixels: &[Vec3]| -> [f64; 5] {
        let mut sums = [0.0; 5];
        for (i, pixel) in pixels.iter().enumerate() {
            let quadrant = (i % 48) / 24 + (i / 48) / 16 * 2;
            let value = f64::from(pixel.element_sum());
            sums[quadrant] += value;
            sums[4] += value;
        }
        sums
    };
    let summary = |runs: &[[f64; 5]]| -> [(f64, f64); 5] {
        std::array::from_fn(|k| {
            let n = runs.len() as f64;
            let mean = runs.iter().map(|r| r[k]).sum::<f64>() / n;
            let variance = runs.iter().map(|r| (r[k] - mean).powi(2)).sum::<f64>() / (n - 1.0);
            (mean, (variance / n).sqrt())
        })
    };
    let seeds = 0..6;
    let cpu: Vec<_> = seeds
        .clone()
        .map(|seed| {
            areas(
                &render::cpu(&scene, RenderSettings { seed, ..settings })
                    .unwrap()
                    .pixels,
            )
        })
        .collect();
    let cpu = summary(&cpu);
    let mut renderer = MetalRenderer::with_tuning(&scene, MetalTuning::production()).unwrap();
    let gpu: Vec<_> = seeds
        .map(|seed| {
            let settings = RenderSettings {
                seed: 100 + seed,
                ..settings
            };
            let output = renderer
                .render(scene.camera, settings, &Default::default(), false, |_| {})
                .unwrap();
            assert_eq!(output.stats.invalid_samples, 0);
            areas(&output.pixels)
        })
        .collect();
    let gpu = summary(&gpu);
    for (k, (a, b)) in cpu.iter().zip(&gpu).enumerate() {
        println!(
            "area {k}: CPU {:.2} +- {:.2}, Metal {:.2} +- {:.2}",
            a.0, a.1, b.0, b.1
        );
        let error = (a.1 * a.1 + b.1 * b.1).sqrt();
        assert!(
            (a.0 - b.0).abs() < 5.0 * error && (a.0 - b.0).abs() < 0.02 * a.0,
            "Area {k}: CPU {a:?}, Metal {b:?}"
        );
    }
}
/// Images of someone who walks take their light from probes; it must be that of the path tracer.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires a Metal GPU accessible to the test process"]
fn metal_light_volume_matches_traced_light() {
    use lumen_rs::{camera::Camera, light_volume::Places, progressive::RenderControl};
    let from = Vec3::new(0.6, 1.5, 3.4);
    let camera = Camera::new(from, Vec3::new(2.8, 0.9, 0.4), 60.0, 1.5, 0.0, 3.0);
    let mut s = scene::Scene::empty(camera);
    let white = s.add_material(Material::matte(Vec3::splat(0.7)));
    let red = s.add_material(Material::matte(Vec3::new(0.7, 0.2, 0.15)));
    let lamp = s.add_material(Material::light(Vec3::splat(12.0)));
    let (x, y, z) = (Vec3::X * 4.0, Vec3::Y * 2.5, Vec3::Z * 4.0);
    s.add_quad(Vec3::ZERO, z, x, white);
    s.add_quad(y, x, z, white);
    s.add_quad(Vec3::ZERO, x, y, white);
    s.add_quad(z, y, x, white);
    s.add_quad(Vec3::ZERO, y, z, red);
    s.add_quad(x, z, y, white);
    s.add_box(Vec3::new(2.4, 0.0, 0.8), Vec3::new(3.0, 0.8, 1.6), white);
    let corner = Vec3::new(1.8, 2.45, 1.8);
    s.add_quad(corner, Vec3::X * 0.4, Vec3::Z * 0.4, lamp);
    s.finish().unwrap();
    let floor = lumen_rs::light_volume::Floor {
        base: 0.0,
        ceiling: 2.5,
        parts: vec![[glam::Vec2::ZERO, glam::Vec2::splat(4.0)]],
    };
    let places = Places::new(&s, &[floor]).unwrap();
    assert!(places.count() > 200);
    let mut metal = lumen_rs::metal_backend::MetalRenderer::new(&s).unwrap();
    let control = RenderControl::default();
    assert!(metal.light_volume(&places, &control).unwrap());
    let quick = metal.walk_preview(camera, 240, 160).unwrap();
    let settings = RenderSettings {
        width: 240,
        height: 160,
        samples: 128,
        ..Default::default()
    };
    let traced = metal.render(camera, settings, &control, false, |_| {});
    let traced = traced.unwrap().pixels;
    // Left, right, top and bottom of the image each keep their own light and color.
    for part in 0..4 {
        let mean = |pixels: &[Vec3]| {
            let inside = |i: usize| match part {
                0 => i % 240 < 120,
                1 => i % 240 >= 120,
                2 => i / 240 < 80,
                _ => i / 240 >= 80,
            };
            let chosen = pixels.iter().enumerate().filter(|(i, _)| inside(*i));
            chosen.map(|(_, p)| p.min(Vec3::ONE)).sum::<Vec3>() / 19200.0
        };
        let ratio = mean(&quick) / mean(&traced);
        assert!(
            ratio.min_element() > 0.75 && ratio.max_element() < 1.3,
            "part {part}: {ratio}"
        );
    }
}
