# Lumen

A Rust path tracer for Apple Silicon, with native Metal compute, a parallel CPU backend, and a desktop viewer that builds images tile by tile. The target is photorealistic final images, evaluated against Blender Cycles on an M1 Pro.

![Lumen apartment viewer](renders/viewer.png)

## Mac app for estate agencies

`mac/` holds Lumen as a Mac app: a catalogue of 36 homes from studio to villa, on one or several levels, plans imported from a PDF or an image, automatic furnishing, photographs of every room and a free walk in 3D. It is written in SwiftUI and calls the engine in its own process, without a server or a browser. It speaks English and French: it follows the Mac, or the choice of its Language menu. The texts are French in the code; `mac/texts/en.json` and `mac/engine/src/english.json` hold the English ones, and the build and the tests fail when one is missing.

```bash
mac/build.sh            # builds target/mac/Lumen.app; needs Xcode and the assets of .runtime
open target/mac/Lumen.app
```

The app contains the models and textures it uses, and keeps imported plans and photographs in `~/Library/Application Support/Lumen`. It is signed for the Mac that built it only.

**Visit** opens a walk through the home. Drag to look around, click a place to walk there around the furniture, or use the arrow keys or WASD / ZQSD, with Shift to go faster. Doors open in front of the visitor. A click on the plan goes there at once, F flies, and the space bar keeps the view as a photograph, taken after the visit. Moving images take their light from a [light volume](docs/ARCHITECTURE.md#light-volume) traced when the visit starts; as soon as the visitor stops, the view is path traced and gets cleaner for as long as they look.

Plans may name their rooms in French or in English. The first import after an installation may wait for macOS to prepare its recognition of text, which Lumen starts in the background when it opens. Imported plans must have straight, horizontal or vertical walls. What Lumen reads is a proposal: the walls, openings and rooms are to be checked in the editor before furnishing. Some models may not be redistributed or used commercially; see [credits](assets/CREDITS.md).

`scripts/launch_film` makes the film that presents the app, from images traced by the engine and views of the app; see [its notes](scripts/launch_film/README.md).

## Run

Install stable Rust and Xcode Command Line Tools on macOS, then:

```bash
cargo build --locked --release --bins
./scripts/setup-denoiser.sh
./target/release/viewer --backend metal --scene interior
```

Both rendering executables default to **1920 × 1080 (Full HD)**. Pass `--width` and `--height` to change the resolution.

The optional denoiser installer downloads a checksum-verified Open Image Denoise release into `.runtime/oidn`. It does not install system libraries. The viewer automatically filters complete passes when that runtime is available. Without it, rendering still works and the viewer reports raw mode.

Use `--backend cpu` for CPU rendering, or `--backend auto` to select an accessible Metal device. A restricted process may be unable to enumerate GPUs even when a normal Terminal session can. An explicitly requested Metal render fails clearly if no GPU is accessible.

The viewer schedules real rendering tiles in center-first passes: 64 × 64 on CPU and 128 × 128 on Metal. The sidebar reports device, elapsed time, estimated remaining time, samples, camera sample throughput, primitive count and BVH size.

The viewer supports walking through the scene. Click the viewer to focus it, then use WASD / ZQSD or the arrow keys to move; hold the right mouse button only to look around. It shows a dense, texture-free point cloud during movement, then starts a fresh full-quality render after 450 ms without camera movement. Moving again interrupts refinement.

| Control | Action |
| --- | --- |
| Right mouse drag | Look around |
| WASD / ZQSD / arrow keys | Walk without holding a mouse button; Shift moves faster |
| F | Toggle walking and free flight, and immediately enter the preview |
| Page Up / Page Down | Ascend / descend in free flight |
| Home | Restore the scene's original camera |
| F5 / F9 | Save / restore this scene's viewpoint in `renders/viewpoints/` |
| Scene buttons | Load a preset |
| Space / Pause | Pause or resume refinement |
| Tab / Raw–Clean | Toggle accumulation and last denoised complete pass |
| R / Restart | Restart refinement at the current viewpoint |
| Cmd+S / Ctrl+S / Save PNG | Export the displayed image to `renders/<scene>-live.png` |
| + / − | Adjust exposure without retracing |
| Escape | Stop refinement and retain its image |
| Close window | Cancel and exit |

Walking keeps the current eye height and uses conservative collision probes against the actual scene. It is a camera guard, not a full character controller: stairs, gravity and a swept capsule are not implemented. Free flight is unrestricted.

The default navigation preview is an architectural point cloud with restrained colors, depth cues and a distinct tint for glass. It samples surface area so that large walls are represented, and avoids displaying blurry textures. Up to 1.2 million points cover a 12 m neighbourhood around the initial camera; the preview point budget adapts to rendering cost. Absolute frame deadlines avoid accumulating relative timer oversleep. The viewer targets 60 FPS, but this is a frame-budget target rather than a guarantee for arbitrary hardware, scene sizes or OS activity. Free flight beyond the sampled neighbourhood can reveal missing preview surfaces; use `--preview-style materials` for an unrestricted geometry preview.

`--preview-style materials --preview-width 480` retains the optional textured headlight preview. Both preview styles intentionally omit physical illumination, smoke and depth of field while moving. Final refinement uses the physical path tracer at the requested resolution, samples and bounce count, including all glass and volume effects. Preview pixels never enter its accumulators, and Save PNG rejects an active movement preview.

![Texture-free point-cloud navigation preview](renders/navigation-preview.png)

The scene, BVH, Metal pipelines and scene buffers remain resident across camera changes. A single pending camera slot replaces obsolete requests, and generation tags prevent old tiles or denoising results from overwriting a newer view. Preview and final film buffers are separate. Point previews return packed display pixels, avoiding full-resolution tone mapping on each movement frame. Denoising guides are camera-specific, created only when a pass needs them, and feature extraction can be cancelled on movement. An OIDN call already executing can finish on its own worker without blocking navigation.

The clean view refreshes at complete passes, with at least three seconds between requests after the first preview. Tile outlines stay visible in both views. Final filtering completes before COMPLETE. Denoising never modifies the accumulators. Timing includes preparation, pauses and filtering.

```bash
./target/release/viewer --backend metal --scene interior-neon --samples 2048 --bounces 50
./target/release/viewer --scene interior --preview-width 960 --settle-ms 450
./target/release/viewer --scene interior-neon --viewpoint renders/viewpoints/interior-neon.json
```

The default final resolution remains 1920 × 1080. `--preview-width` changes only the movement preview; `--settle-ms` changes the quiet period. F5 saves the camera basis, lens and exposure. `--viewpoint` restores them in either the viewer or command-line renderer (including the saved exposure), adapting aspect ratio to the requested output dimensions:

```bash
./target/release/lumen-rs --backend metal --scene interior-neon \
  --viewpoint renders/viewpoints/interior-neon.json --samples 2048 --bounces 50 \
  --denoise --exr --output renders/chosen-view.png
```

Compiler experiments, quality gates and the official Apple references are documented in [Metal performance work](docs/metal-performance.md).

The [apartment demo capture and film editor](docs/demo-film.txt) produce a 28-second,
4:5 video from the actual navigation renderer, progressive viewer UI and final
Full HD image, with kinetic French typography, short spatial transitions and an optional
original electro soundtrack. Accented capitals share a common baseline.

## Render to files

```bash
./target/release/lumen-rs --list-devices
./target/release/lumen-rs --backend metal --scene interior \
  --width 1920 --height 1080 --samples 1024 --bounces 16 \
  --denoise --exr --output renders/final.png
```

Each render writes a PNG and a JSON performance report. `--exr` preserves linear RGB in OpenEXR. `--denoise` also saves the unfiltered result as `final-raw.png` and `final-raw.exr`. Compare raw and clean results when checking fine detail or caustics. PNG uses an ACES-style fitted curve followed by sRGB; this is not a full ACES color-management pipeline.

For a brighter daytime apartment photograph, start with `--scene interior --exposure 1.5`. The viewer's `+` and `−` keys adjust exposure in 0.25 EV steps without retracing. Exposure changes the displayed image and PNG, while the linear EXR, light transport and materials remain unchanged. More samples reduce noise; they do not increase exposure. The opposing facade shades this apartment, and HDR environment importance sampling remains future work.

## Light transport and performance

- Multi-bounce global illumination, soft shadows, area-light sampling and multiple importance sampling.
- Lambert diffuse plus GGX reflections, with visible-normal microfacet sampling.
- Smooth dielectric transmission, exact dielectric Fresnel, total internal reflection, and Beer–Lambert absorption through up to 16 properly nested closed boundaries.
- Thin clear-glass envelopes with Fresnel reflection and straight-through shadow transmission, plus diffuse-transmitting fabric and paper shades. These are thin-surface approximations; solid refractive volumes retain their separate transport model.
- Closed, displaced water meshes with time-dependent waves, refraction and absorption. Water is an optical model, not a fluid solver.
- A bounded participating medium with fog, clouds, incense or dielectric-bound particle suspensions, delta tracking, residual ratio tracking for suspension shadows, multiple scattering and a Henyey–Greenstein phase function.
- Subpixel antialiasing, thin-lens depth of field, sRGB color decoding, linear data maps, tangent-space normal mapping and bilinear sampling.
- A flat 16-bin SAH BVH, near-first traversal, early-out shadow rays, stack-based path state, Russian roulette and Rayon parallelism.
- Native Metal compute with shared scene records and shared-memory image buffers. Production rendering is a wavefront: small kernels intersect, shade, test shadows and start new paths over compact queues of live paths, using a four-way BVH and a texture layout in 4 × 4 blocks that preserves every value. Commands adapt to completed GPU timings toward a 20 ms budget, with two outstanding at most. An image does not depend on queue order, pool size or command length. CPU tiles remain 64 × 64. No artificial delays or dropped samples; no per-bounce heap allocations.
- Light selection learned per region of the view: pilot paths find the places a view reaches, test rays measure which lights, and which parts of the sky seen through windows, arrive there. Diffuse bounces are guided the same way. Every light and direction keeps a non-zero probability, so the estimate stays unbiased. Pixels use stratified (Sobol) samples.
- Deferred Metal hit attributes: opaque shadow blockers need intersection tests only; normals and UVs are evaluated for the nearest accepted surface. Opacity masks and transmitting glass still evaluate the attributes they need. Fixed-sample renders skip unused variance calculations.
- Optional adaptive sampling, disabled by default because statistical stopping can bias estimates and miss rare bright paths.
- Optional albedo/normal-guided Open Image Denoise filtering, on the GPU when it is supported.

Caustic paths are represented by path tracing, but difficult specular-to-diffuse paths can converge slowly. There is **no dedicated caustic solver** yet. Denoising does not establish transport accuracy or remove that sampling limitation. Native Metal acceleration structures remain experimental and disabled by default. Performance claims are limited to the recorded comparisons below.

Metal reports command count, total GPU command time, longest command, maximum batch size, tile size and threads per threadgroup in each JSON report. The 20 ms target is a scheduling heuristic, not a hard latency guarantee: scene complexity, competing applications and system load can change execution time. A one-sample tile can exceed the target. A failed command stops the render with its driver diagnostic and sample range; partially written work is not silently retried.

The viewer caches the scaled, tone-mapped image until visible pixels, exposure, display mode or window size change. Controls and tile activity remain live. A bounded update queue lets the renderer continue between UI frames. `--threads` controls CPU rendering and auxiliary Rayon work; Metal dispatch parallelism is independent of that setting.

### Samples and reflections

`--samples` controls camera paths per pixel. `--bounces` limits the number of surface or volume interactions along each path. Every path intersects the complete scene through its BVH, so increasing these settings does not enable additional objects: it improves convergence or admits longer chains of interactions. Russian roulette can end paths early, compensating the surviving paths' weights. The hard bounce limit still truncates longer paths.

For a longer Full HD night render:

```bash
./target/release/viewer --backend metal --scene interior-night --samples 2048 --bounces 50
```

This requests about 4.25 billion camera paths. Four times as many independent samples typically halves raw sampling noise and takes roughly four times the transport work. More bounces help when the current depth omits meaningful light paths; they do not repair incorrect geometry, materials or light intensity. More samples also do not force shadowed surfaces to become brighter. The current limits are 1,048,576 samples per pixel and 64 interactions; those are validation limits, not practical targets or guarantees of convergence.

## Scenes

The `nantes-apartment` and `nantes-apartment-empty` presets add a manually
transcribed real apartment reference with six spaces and eight exterior openings.
They share the same architecture and camera, with removable staging in the first.
The dimensioned plan, source information and explicit assumptions are recorded in
[`scenes/nantes-apartment.plan.json`](scenes/nantes-apartment.plan.json).
See [the reference study and commands](docs/nantes-apartment.txt).

Any apartment can be described the same way. `--plan file.plan.json --room all`
checks the transcription against the printed dimensions, areas and furniture outlines
of the drawing, builds it with real models of doors, windows and furniture, dresses it,
and renders one photograph per room. See [the plan format](docs/plan-format.md).
Lumen does not read images or PDFs: a person or an assistant transcribes the plan.

The furnished apartments need models that are not in the repository. Run
`scripts/prepare-plan-models.py` with Blender once; the plan format page gives the
command and the license limits. The empty preset needs no download.

| Studio | Interior | Outdoor |
| --- | --- | --- |
| ![Glass, gold and ceramic](renders/studio.png) | ![Chevron parquet apartment](renders/interior.png) | ![Courtyard and water](renders/outdoor.png) |

The interior contains Hungarian-point parquet, white painted timber casements with rounded meeting stiles, molded glazing beads, crémone hardware and subtly wavy glass. Irregular gathered curtains, cast-iron radiators and scrollwork balcony rails complete the window bays. Wall trim uses mitered profiles, with a continuous lower panel behind the sofa. The wool rug combines displaced backing with 58,200 short, rounded boucle loops, textured from the wool maps. Overlapping analytic beads form each thick cord without pointed tips or a long fringe. Only the table's two floor supports compress the pile; the open space between them retains its full wool depth. Existing furniture and plant meshes retain their texture maps.

`interior` and `interior-night` share the same camera and furnishing. The night version disables sunlight and switches on the sourced rattan pendant, sourced arc floor lamp and cabinet lamp. The pendant retains its full 80 mm glass bulb around a compact emitting element. Its masked source shade is replaced with interlaced cane following the original profile, projecting real woven shadows. Cloth lamp shades transmit light from their bulbs, and both floor-level leads reach plugs and a wall outlet. An exterior facade provides depth through the windows. Monet's *Water Lilies* is mapped, without stretching, onto a canvas centered within the large wall panel.

| Daylight | Evening lamps |
| --- | --- |
| ![Apartment in daylight](renders/interior.png) | ![Apartment lit by the pendant and arc lamp](renders/interior-night.png) |

```bash
./target/release/viewer --backend metal --scene interior
./target/release/viewer --backend metal --scene interior-night
# Matching Full HD final images:
./target/release/lumen-rs --backend metal --scene interior --samples 128 --denoise --exr --output renders/interior.png
./target/release/lumen-rs --backend metal --scene interior-night --samples 256 --denoise --exr --output renders/interior-night.png
```

The lamps are existing generic source assets, not manufacturer-certified product replicas. Their emission is tuned for this scene, not calibrated in lumens. Wool loops use the opaque surface BRDF; dedicated fiber scattering and cloth simulation remain future work.

### Neon apartment

`interior-neon` keeps the same apartment and furnishings, with a camera shifted left to show the right-hand wall. Wall-mounted cornices run around the entire room perimeter. Recessed warm-white strips sit about 24 cm below the ceiling, behind a raised lip: the visible light is reflected from the ceiling, with no central ceiling frame. The pendant, coffee table, sofa and rug share the large wall panel's axis; the smaller rug retains the same wool-loop density and leaves a passage beside the sideboard.

The white **Cangem'sss** sign is centred above the sideboard. Its 2.4 m wide original italic script, level baseline and sweeping underline take inspiration from Miami/Vice City lettering. It uses 15 mm glass jackets, separate luminous cores, raised crossovers, electrode sleeves, ceramic boots, metal clips, screws and wiring into a recessed service box. Wall spill, reflections, shadows and indirect illumination come from path tracing. The glass jacket uses the renderer's thin-shell Fresnel model; cylindrical wall refraction and dispersion are not simulated.

The windows in this variant use closed glass panes with submillimeter waviness and slightly varying thickness. The two glass surfaces have different slopes to bend transmitted rays subtly. The daylight and original night presets retain their previous glazing and camera.

The open floor area toward the centre of the room contains a **1.90 m clear-glass guardian lion**, including its carved pedestal. It uses SolidXperts' detailed scan with 986,376 triangles after local scan repairs and base leveling. The sculpture faces into the room on a separate **1.76 m round wool rug**, with about 30 cm of parquet between it and the main rug. The rug accommodates the larger pedestal while keeping the yarn at its original physical size. The glass uses IOR 1.52, Fresnel reflection, refraction, total internal reflection and weak volume absorption. Its warm reflections come from the apartment lighting. This asset is **CC BY-NC 4.0**, separately from the engine's MIT license; see [its attribution and modifications](assets/models/guardian_lion/NOTICE.md).

```bash
./target/release/viewer --backend metal --scene interior-neon --samples 2048 --bounces 50
./target/release/lumen-rs --backend metal --scene interior-neon --samples 256 --bounces 50 \
  --denoise --exr --output renders/interior-neon.png
```

![Warm cove lighting and white neon in the apartment](renders/interior-neon.png)

The bundled image is a 1920 × 1080, 64-sample denoised preview with a 50-bounce limit. The command above uses 256 samples for a longer render. Raw PNG and linear EXR files are preserved locally.

To inspect the same sign front-on at Full HD, with no change to its geometry or materials:

```bash
cargo run --release --example render_neon_detail -- 128
```

This writes `renders/neon-detail.png` and preserves the raw linear EXR and PNG alongside it.

![Level white script neon and its mounting fittings](renders/neon-detail.png)

To inspect the glass sculpture at Full HD in the same apartment, without hiding any geometry or changing its lighting:

```bash
cargo run --release --example render_sculpture_detail -- 256
```

This writes `renders/sculpture-detail.png` and preserves the raw PNG and linear EXR. Glass caustics still use the existing path tracer; this scene does not add a dedicated caustic solver or spectral dispersion.

![Clear-glass guardian lion on its separate round wool rug](renders/sculpture-detail.png)

An incense stick sits in a glazed ceramic dish beside the sideboard lamp. Its glowing ember feeds a fine, curling smoke plume that scatters the apartment's actual lighting. The plume is a static procedural density field with a narrow stem, twisting wisps and a soft upper fade. CPU and Metal both use delta tracking for scattering and ratio tracking for shadow attenuation inside a small bounding volume.

```bash
cargo run --release --example render_incense_detail -- 256
```

This writes a Full HD close-up to `renders/incense-detail.png`, retaining the raw PNG and linear EXR. The `interior-neon` preset now contains participating media; the existing Cycles comparison exporter reports that volumes are unsupported instead of silently omitting the smoke. The other apartment presets remain available for that comparison.

![Incense smoke illuminated beside the sideboard lamp](renders/incense-detail.png)

The strips use a warm-white RGB tint; source intensity is scene-tuned rather than calibrated in lumens. No postprocessed glow is used to replace light transport. The cornice is an original profile informed by [Orac indirect-lighting guidance](https://www.oracdecor.com/en_ie/faq) and [NOËL & MARQUET installation principles](https://noel-marquet.be/en/faqs/cat4_indirect-lighting), not a manufacturer-certified product replica. Neon construction references include [Krypton Neon component diagrams](https://www.neonshop.com/Tech/specs.html). For the equivalent Blender workflow, see [rounded curve geometry](https://docs.blender.org/manual/en/4.3/modeling/curves/properties/geometry.html) and [Andrew Price's neon tutorial](https://www.blenderguru.com/posts/2019/neon).

The opposite Haussmann-style building has six occupied levels, continuous balconies at the second and fifth floors, limestone cornices and consoles, recessed casements and a mansard roof with slate, raised zinc seams, dormers and terracotta chimney pots. Window guards and balcony fronts use imported licensed ironwork. Apartments vary in curtain color and opening, shutters, blinds, furnishings and lighting. The street lies 7.3 m below the apartment floor, with seven public lamps lighting the surroundings. Day and night use photographic 4K HDR skies with clouds, shared by background, reflection and indirect-light rays. These distant clouds are environment imagery; the incense retains its separate volume simulation. See [architecture references, models and preview commands](docs/haussmann-exterior.md).

![Haussmann exterior at night](renders/haussmann-night.png)

Full HD development previews: [daytime roof and façade](renders/haussmann-day.png)
and [imported window railing](renders/haussmann-railing.png). Their sample counts
and render settings are recorded in the accompanying JSON files.

The courtyard includes a closed wavy water volume, stone coping, a timber pergola and modeled leaves. The clouds preset demonstrates a procedural scattering volume; it is not a weather simulation or a measured atmospheric model.

Original geometry and the vessel generator are included. The Poly Haven furniture and scanned textures are redistributed under CC0; the Wayfair sofa and rattan pendant use CC BY 4.0; see [asset credits](assets/CREDITS.md).

## Coastal villa and mosaic pool

```bash
./target/release/viewer --backend metal --scene coastal-villa --samples 2048 --bounces 50
```

A stepped seaside villa combines imported furniture and joinery, displaced stone,
individual timber boards, a planted lawn and a blue mosaic pool with a gold dolphin.
Six submerged lights illuminate water with refraction, absorption and subtle
particle scattering. Three floating opal globes add reflections shaped by local
geometric ripples.
Fitted stone paving uses individual slabs and mitered pool coping. The viewer
adds time and sun-direction controls.
**Prepare the free local-only models before opening this preset:**
[setup, sources, controls and optical limits](docs/coastal-villa.md).

![Coastal villa](renders/coastal-villa.png)

![Submerged gold mosaic dolphin](renders/coastal-pool.png)

![Floating globes and water reflections](renders/coastal-water.png)

![Opal plastic floating lamp with internal LEDs and a resolved waterline](renders/coastal-lamp.png)

## Import and scene files

```bash
./target/release/lumen-rs --scene studio --obj path/to/model.obj --obj-scale 0.1
./target/release/lumen-rs --scene-file scenes/glass-study.json --output renders/custom.png
```

OBJ import supports triangulation, normals, UVs, diffuse MTL texture maps, OpenGL normal maps (`norm`), roughness/metallic maps (`map_Pr`/`map_Pm`) and factors (`Pr`/`Pm`), opacity cutouts (`map_d`, threshold 0.5), scaling, Y rotation and material overrides. Texture paths resolve relative to their MTL file. JSON paths resolve relative to the scene file. Scene units are meters; rotations are degrees. Normal maps use the mesh UV tangent frame; mirrored UVs retain their handedness. Data maps are loaded without sRGB decoding. JSON materials support `texture`, `texture_scale` and `texture_strength`. Positive scale uses UVs; negative scale uses world projection.

See [glass](scenes/glass-study.json), [water](scenes/water-study.json), and [fog](scenes/fog-study.json) examples. Glass geometry must be closed and consistently wound. Cameras starting inside glass, arbitrary overlapping dielectric volumes, rough transmission, runtime glTF import, blended opacity, velvet sheen and mipmaps are not supported yet.

## Validate

GitHub Actions runs formatting, Clippy, the standard test suite, release builds and CPU render/viewer smoke checks on macOS. Ubuntu CI is outside the current Apple Silicon support target. Native Metal runtime validation is performed separately on a machine with an accessible GPU.

```bash
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo test --locked --release --lib oidn_reduces_noise -- --ignored
./scripts/check-metal.sh
```

The OIDN test requires the optional runtime. The Metal tests require an accessible GPU and check all six presets, CPU/GPU luminance agreement, finite samples, exact GPU batch invariance, partial offline tiles and adaptive stopping. Those tests are explicitly ignored in the standard suite; an ignored test is not a GPU validation.

```bash
./target/release/viewer --headless-preview renders/viewer.png --scene interior --samples 128
```

The headless preview exercises UI drawing and tile integration; it does not verify native window events.

## Compare with Cycles

Install Blender, then run from a normal Terminal session:

```bash
python3 scripts/compare-cycles.py --backend metal --scene studio --quick
python3 scripts/compare-cycles.py --backend metal --scene interior --output renders/cycles-interior
```

The script exports the assembled scene, renders independent high-sample references and repeated candidate images in each engine, and records linear RMSE, relative L2 error, high-percentile pixel error and process wall time. The report includes Blender version, device, settings and shader-mapping differences. Use `--quick` to validate the pipeline with smaller images and references. The first Cycles Metal run may compile shaders for several minutes; full reference runs can take much longer than previews. Read [the comparison protocol](docs/BENCHMARKING.md) before interpreting results.

For transport-only Lumen measurements:

```bash
python3 scripts/benchmark.py --backend both --repeats 3
```

To compare an earlier binary against the current build with exactly matching raw pixels:

```bash
python3 scripts/compare-metal-performance.py --baseline /path/to/earlier/lumen-rs
cargo run --release --example benchmark_viewer
```

The paired Metal benchmark alternates execution order, defaults to Full HD with 16 samples and 50 bounces, and rejects changed scene counts, incomplete sampling or any linear pixel difference. Keep other renders paused. The viewer example measures unchanged-frame CPU drawing separately; its ratio is not a light-transport speedup.

An earlier [M1 Pro validation record](docs/VALIDATION.md#metal-throughput-with-identical-pixels) reports a **2.10× transport speedup** over `9e40a6f` on the complete Full HD night scene at 16 samples and 50 bounces, with exact raw-pixel equality across three paired runs. This is not a measured duration for a complete 2,048-sample render.

The current [lossless Metal traversal pass](docs/metal-performance.md#rebuilt-executable-versus-the-previous-release) enables compact BVH nodes, split geometry and shading data, cached ray bounds and two bounded tile submissions. A direct comparison with the previous build measured **49.87 → 30.97 seconds (1.61× throughput, 37.9% less time)** on the Full HD neon apartment at 16 spp and 50 bounces, with identical linear EXR pixels across three paired runs. Native Metal traversal and a four-way BVH remain explicit experiments.

A [follow-up comparison](docs/metal-performance.md#further-lossless-experiments) tested smaller records, spatial pixel ordering, wider launches and cached visibility flags. All retained the tested raw pixels, but none established an additional production speedup. The validated defaults remain in place. Experimental tuning is available through `benchmark_metal_tuning`; it does not lower final-render quality settings.

Camera samples per second are not rays per second. Every sample can trace several path and shadow rays. No result in this repository establishes that Lumen is faster than a production renderer at equal final-image quality.

## Design

Read [architecture and Rust conventions](docs/ARCHITECTURE.md) and [the development priorities](docs/ROADMAP.md). Rust handles scene processing, transport on CPU, scheduling and the native application. The GPU kernel uses Metal Shading Language. Release builds use thin LTO.

Transport foundations follow [PBRT's path tracer](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer), [BVH construction](https://pbr-book.org/4ed/Primitives_and_Intersection_Acceleration/Bounding_Volume_Hierarchies), and [volume transmittance estimators](https://pbr-book.org/4ed/Volume_Scattering/Transmittance). Denoising uses the [Open Image Denoise C API](https://www.openimagedenoise.org/documentation.html).

Code: MIT license. Copyright © 2026 Pierre CANGEMI. Bundled assets retain the individual licenses listed in [asset credits](assets/CREDITS.md), including the noncommercial guardian-lion scan.
