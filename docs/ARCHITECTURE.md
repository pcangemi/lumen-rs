# Architecture

## Data flow

A built-in preset or validated JSON file produces geometry and materials. OBJ meshes are triangulated once at load time. BVH construction reorders primitives into contiguous leaf ranges; only then are emissive primitives indexed and their sampling probabilities normalized.

OBJ import uses the same minimum triangle area as scene validation so that scaling detailed glass models down does not silently remove valid faces. CPU and Metal triangle intersection use a relative determinant cancellation tolerance instead of a fixed world-area cutoff. The guardian-lion conversion retains the scanned carving, repairs its shell and levels its pedestal before import; it is a solid dielectric, not an alpha-blended or thin-glass surface.

The renderer owns this immutable scene. Each camera sample has a deterministic random stream based on pixel index, sample index, and seed. Path state stays on the stack. The CPU backend distributes independent pixels through Rayon. The progressive backend schedules 64-pixel tiles in center-first passes. Metal consumes the same geometry, material, camera, light and BVH records, rearranged for the GPU. It renders as a wavefront: separate kernels intersect, shade, test shadows and start new paths, over queues of live paths that the GPU sizes itself. Commands adapt to completed GPU timings toward 20 ms, with two outstanding at most. Each pixel accumulates its own samples in order, so the image does not depend on queue order or command length; GPU regressions check exact pixel equality across batch limits and between the offline and progressive modes. Offline rendering reads the film once at completion; the viewer reads completed 128-pixel tiles. Metal defers normals and UVs until the nearest accepted intersection, except when opacity or thin-glass transmission requires them during traversal. Opaque shadow rays return after the geometric intersection. Fixed-sample rendering skips unused variance updates; radiance accumulation and random streams remain unchanged.

The native window owns a separate linear image. A persistent worker sends completed tile copies through a channel bounded to 64 events. Pause and cancellation use atomics checked at tile boundaries. Camera requests share a single replaceable slot; a generation tag rejects stale tiles and denoised snapshots. Restarting at a different camera retains scene data, shader pipelines and GPU scene buffers. Switching scenes closes the old worker and drops its event receiver.

Navigation uses a separate area-sampled point cloud by default. It contains up to 1.2 million points within a 12 m neighbourhood of the initial viewpoint. Large triangles are clipped before sampling, keeping broad walls and floors represented. This approximation affects only navigation, not the scene or final render. Metal renders depth-tested point sprites into an offscreen color target and blits packed pixels for display. A wider, low-contrast point pass closes visual gaps; smaller bright points keep the scan appearance legible. Point density adjusts toward a 8 ms preview-work budget, leaving room for input and presentation within the 16.7 ms display target. Texture-free packed previews bypass tone mapping; the optional material preview uses a separate primary-ray kernel. CPU fallback projects the same point cloud. Camera movement cancels refinement; after a quiet interval, a cleared film accumulates full physical paths again. Denoising guides use the selected camera and can be cancelled during feature extraction.

The 64-byte medium record supports homogeneous fog, procedural clouds and a local incense plume. Its density selector is shared by Rust and Metal. Incense parameters encode the source and height; a twisting, widening ribbon defines a static density field bounded by the extinction majorant. It uses the same delta tracking, ratio tracking, phase sampling and light visibility as the cloud volume. The shape is evaluated only for candidate collisions inside its bounds; it allocates no voxel grid. The comparison exporter rejects participating media until it can preserve their density and transport.

## Light volume

Someone who walks through a home needs an image every 30 ms, far less than path tracing takes. The Mac app prepares the light of the home once, in about two seconds, and moving images then need only two rays per pixel.

Probes stand 40 cm apart on the floor plan and on four levels, except inside furniture and walls. Each one stores the light arriving around the six directions of the axes, and the distance it sees in every direction. The light is gathered on the GPU in ten rounds. Rays leave each probe, find a surface, and take its light from the probes of the round before, so each round adds a bounce. Lamps are aimed at directly, because rays would rarely meet them. Sunlight stays out of the probes: its edges are sharp, so every image tests it with one ray per pixel.

A surface takes its light from the eight probes around it. Probes behind the surface, or whose recorded distance shows that something stands in between, count for almost nothing; this keeps light from crossing walls. Textures are averaged over each pixel, and mirrors get a ray of their own. The result has no contact shadows and no sharp reflections on polished floors. It is used only while the visitor moves, never for a photograph.

`walk_through light PLAN FOLDER`, an example of `mac/engine`, saves a moving image of every room beside a traced one. In the seven rooms of the 65 m² home of the catalogue, their mean light differs by up to about 30 percent. A GPU test compares the two in a closed room.

## Modules

| Module | Responsibility |
| --- | --- |
| `geometry` | Rays, primitive intersections, normals, surface sampling, origin offsets |
| `bvh` | SAH construction, flat nodes, closest-hit and shadow traversal |
| `material` | Procedural colors, GGX, Lambert, dielectric Fresnel |
| `integrator` | Path throughput, light sampling, MIS, absorption, medium stack, Russian roulette |
| `camera` | Perspective projection and thin-lens sampling |
| `rng` | Reproducible random streams and directional sampling |
| `scene` | Scene assembly and OBJ/MTL import |
| `scene/file` | JSON schema and validation |
| `scene/presets`, `scene/apartment` | Studio, day/night/neon apartment, courtyard and cloud demonstrations |
| `scene/apartment/atmosphere` | Sourced lighting, rattan weave, curtains and canvas |
| `scene/apartment/exterior` | Recessed masonry facade, glazed rooms and public street lighting |
| `scene/apartment/sculpture` | Licensed glass guardian lion, physical scale and separate round wool rug |
| `scene/apartment/incense` | Ceramic dish, smouldering incense stick and local smoke volume |
| `scene/plan` | Apartments from plan files: format, room layout, checks against the drawing, catalogue models, joinery, dressing, room viewpoints |
| `scene/water` | Closed displaced meshes with time-dependent waves |
| `texture` | Background decoding, compact atlas and bilinear sampling |
| `light_environment` | Adaptive tree over a sky panorama, for sampling its bright parts |
| `light_grid` | Per-region light and bounce-direction distributions learned for a view |
| `light_volume`, `metal_volume`, `volume.metal` | Probes of light in the air of a home, and images for someone who walks |
| `medium` | Delta tracking, ratio tracking, cloud and incense density, phase sampling |
| `denoise` | Optional OIDN C API, surface guides and separate filtered output |
| `comparison`, `bin/compare` | Scene snapshots and linear image-error measurements |
| `render` | Offline CPU scheduling, settings, statistics |
| `progressive` | Tiled CPU rendering and shared job controls |
| `metal_backend` | Metal device, pipeline, shared buffers, dispatch, readback |
| `metal_wavefront`, `wavefront.metal` | Production scheduling over queues of paths |
| `metal_bvh4`, `metal_textures` | GPU layouts of the hierarchy and of textures |
| `pathtrace.metal` | GPU transport and traversal |
| `photo` | Photographic development: exposure, white balance, film curve, glare, grain |
| `output` | Exposure, display transform, PNG, OpenEXR, metadata |
| `navigation` | Camera movement, walking guard and saved viewpoints |
| `point_cloud`, `metal_points` | Navigation surface sampling and depth-tested point sprites |
| `viewer_ui` | Window-independent interface drawing |
| `bin/viewer` | Native window, controls, worker lifecycle, event handling |

The native viewer retains the scaled display image across frames. Render events invalidate it when visible pixels change; exposure, resize and raw/clean selection are part of the cache key. Controls and tile outlines are drawn every frame. The worker event queue is bounded to 64 entries to absorb bursts of completed tiles.

### Section of a home

`Scene::section` cuts a home at a height, to look into it from above: camera rays start on that plane, and walls that it cuts show a pale face. Zero, the default, changes nothing. Only camera rays are concerned, so the light of the rooms is that of the whole home. The Metal backend and the guides of the denoiser support it; the CPU integrator does not. `mac/engine/examples/film_shots.rs` uses it.

### Walking through a home

`mac/engine/src/visit.rs` says where someone can stand and pass, `ways.rs` finds the way on a grid of 10 cm. The whole width of the shoulders is swept by rays, since posts and the feet of lamps are thin. Railings are thinner still, so the edges of holes and the sides of stairs are barriers of their own, read from the drawing, with an opening where a stair arrives. Leaves and handles of doors move away. Ways are planned with 3 cm more room than the steps that follow them, and someone who is stopped looks for another way once.

To check a change, let `film_shots` walk through every room of the homes with storeys: with `"frames": 0`, a shot is only walked, in steps of 2 cm, and fails where someone gets stuck.

### Reading a plan

`mac/engine/src/reader.rs` finds walls and openings in the image of a page, `words.rs` the names and areas of rooms, and `closing.rs` finishes the walls with what the names teach:

- a gap that parts two named spaces is a door or a passage; one that would leave a space without a name is not;
- walls in a line on both sides of a corridor are not one wall with a passage: the corridor goes on, unless a name on each side says otherwise;
- gaps wider than a door are only considered once the rest is settled, those whose wall ends are drawn first;
- a thin wall that stands on the hinge of a door and has its length is its leaf.

Changes to these rules are compared on a set of real and drawn pages: the number of rooms closed and of areas that agree with the written ones must not go down on any of them.

## Conventions

- All identifiers, comments, diagnostics, UI labels, documentation, and commit messages are English.
- Use `snake_case` for functions and fields, `UpperCamelCase` for types, and `SCREAMING_SNAKE_CASE` for constants.
- Run `cargo fmt` and keep `cargo clippy --all-targets -- -D warnings` clean.
- Prefer explicit names for application state. Conventional symbols such as `wi`, `wo`, `pdf`, and `eta` are appropriate within rendering equations and are documented at the API boundary.
- Use `Result` for loading, validation, device, and output failures. Do not silently replace a requested Metal render with a CPU render.
- Keep changes to CPU transport and Metal transport synchronized. Validate their statistics on an accessible GPU after changing either implementation.
- Do not add `unsafe` to geometry or transport code. Unsafe operations are confined to shared Metal buffers after command completion, documented Metal Objective-C selectors and the OIDN C ABI. Each has explicit ownership and safety comments.
- Keep GPU layouts explicit with `repr(C)` and `Pod`; test record sizes. Packed arrays exist for the GPU ABI, not as a general application coding style.
- Avoid allocating in the path-bounce loop. Allocate scene buffers once, and reuse image accumulators across passes.
- Add regression tests for numerical behavior, concurrency boundaries, malformed input, and layout contracts rather than tests that simply restate implementation details.

## Numerical scope

Distances are in meters. Rendering uses single-precision, linear RGB rather than a spectral representation. BRDF directions point away from the surface; ray directions are normalized. Geometric normals determine medium transitions and ray offsets; smooth normals determine opaque shading. Where the vertex normals of a small opaque facet describe a curve, light connections and bounces start from that curve and not from the flat facet (`Primitive::curved`), so that facets do not shadow each other near the edge of the light.

Sphere intersections use the distance to the ray's closest approach. This avoids cancellation between scene-scale squared distances when intersecting millimeter-sized wool beads. Both backends normalize the resulting surface normal. Regression rays check hits, silhouette misses and exits at distances up to 30 m.

The apartment's boucle yarn uses eight overlapping analytic beads per loop. Short, thick cords provide rounded relief with fewer primitives than the earlier thin polygonal strands. The backing and beads share the wool maps, with attenuated normal-map slopes. Geometry still uses the opaque surface model, not fiber scattering. Dense world-textured opaque sphere groups export to native Cycles point clouds, one object per material, through Blender's [Mesh to Points node](https://docs.blender.org/manual/en/4.0/modeling/geometry_nodes/mesh/operations/mesh_to_points.html). The importer reconstructs projected tangent frames for their normal maps; sparse and emitting spheres retain tessellated geometry. `scripts/check-cycles-spheres.py` exercises a 465,600-sphere cloud and material graphs in Blender without generating one object per bead.

The CPU chooses lights by area-weighted emitted luminance; Metal chooses them with the light grid, which keeps a share of that distribution so that no light is ever excluded. Both use the power heuristic. Smooth specular paths use delta events and cannot be sampled by direct-light connections through solid refractive glass. Caustics may appear through path sampling, but can be very noisy. The bounce cap truncates transport. Adaptive stopping is optional and introduces additional estimator bias.

Thin glass is a separate model for locally parallel interfaces in air. It sums internal Fresnel reflections and transmits in the incident direction, approximating a thin envelope without tracing its wall thickness. Shadow traversal accumulates these transmission factors while retaining early-out occlusion for opaque objects. Straight transmission preserves the preceding sampling vertex and updates its probability for MIS; reflected paths remain specular. This exception does not make direct-light connections through solid refractive glass valid. Thin fabric/paper instead mixes the opaque BRDF with a cosine-weighted diffuse transmission lobe; neither kind requires a new GPU record layout.

The envelope model follows the [thin dielectric formulation in PBRT](https://pbr-book.org/4ed/Reflection_Models/Dielectric_BSDF#ThinDielectricBSDF). Regression tests compare accumulated shadow losses with the analytic result and next-event estimation with pure path sampling.

One optional bounded medium occupies air outside closed dielectrics. Homogeneous extinction has analytic shadow transmittance; procedural clouds use delta tracking for collisions and ratio tracking for shadows. The global majorant is conservative because density remains in [0, 1]. The implementation does not support overlapping participating media or spatial majorant grids.

The viewer runs OIDN on a separate worker with a bounded request queue. Albedo and normal guides are sampled with the rendering camera. Filtering operates on a separate image after complete passes, and completion waits for the final filtered image. Offline rendering filters after transport. Neither mode feeds filtered pixels back into accumulation. The raw image remains available for checking detail, noise and bias.

Image textures include base color, tangent-space normals, roughness, metalness and binary opacity. Rough transmission, spectral dispersion, motion blur, subsurface transport and a dedicated caustic estimator remain unimplemented. Native Metal acceleration structures are an explicit experiment, disabled in production because they failed the apartment's exact-pixel gate.

## Validation status

The standard suite checks BVH traversal against brute force, parallel slab boundaries, surface interpolation, dielectric Fresnel and total internal reflection, approximate BRDF energy and reciprocity, constant-radiance transmission through clear glass, outward box winding, OBJ rendering, thread determinism, GPU record sizes, progressive/offline equivalence, cancellation, texture filtering, MTL-relative texture paths, water boundary orientation, Beer–Lambert slab transmission, phase-function sampling and volume transmittance.

Native-window input requires a desktop session, and Metal execution requires an accessible GPU. The headless UI preview and shader compilation do not establish those runtime properties. The optional OIDN test checks noise reduction against a known constant field. The ignored GPU tests cover all six presets, batch invariance, partial tiles, adaptive stopping, camera resets, cancellation and lossless layout variants on an accessible device.

A dependency of the Metal binding (`block` 0.1.6) emits an upstream future-compatibility warning on the current Rust toolchain; project code passes Clippy without warnings.

Participating media may bind to a closed dielectric material using the reserved fourth parameter. The active nested material controls collisions and shadow extinction, so pool particles do not affect air. Dissolved RGB absorption is evaluated independently, including the segment before a volume collision and direct-light connections.
