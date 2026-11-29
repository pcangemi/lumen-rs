# Coastal villa

`coastal-villa` is a sunset exterior with two stepped, furnished pavilions, a
12 × 3.6 m mosaic pool, a planted lawn and a rocky sea frontage. Dimensions are
in meters; output defaults to 1920 × 1080. The reference guides composition,
construction and lighting. This is an original adaptation, not a measured replica
of the photographed property.

## Prepare the free assets

The CC0 assets are included in Git. The BlenderKit models are freely downloadable
but licensed for use in renders rather than redistribution as extractable assets.
Their original files and converted meshes stay in ignored `.runtime/` folders.
Download and convert them once before opening this preset:

```bash
/Applications/Blender.app/Contents/MacOS/Blender --background --disable-autoexec \
  --python-exit-code 1 --python scripts/prepare-coastal-local-assets.py
CARGO_HOME=/tmp/lumen-cargo cargo build --locked --release --bins
```

The script checks pinned SHA-256 digests and disables automatic source scripts.
If a provider changes a file, it stops instead of silently accepting a new asset.
Other presets do not require this preparation. To restore the bundled CC0 sources:

```bash
/Applications/Blender.app/Contents/MacOS/Blender --background --disable-autoexec \
  --python-exit-code 1 --python scripts/prepare-coastal-assets.py
```

## Render and choose lighting

```bash
./target/release/viewer --backend metal --scene coastal-villa --samples 2048 --bounces 50

./target/release/lumen-rs --backend metal --scene coastal-villa \
  --time 18.5 --sun-azimuth 230 --samples 512 --bounces 50 \
  --denoise --exr --output renders/coastal-villa.png

./target/release/lumen-rs --backend metal --scene coastal-villa \
  --viewpoint scenes/coastal-pool-view.json --samples 512 --bounces 50 \
  --denoise --exr --output renders/coastal-pool.png

./target/release/lumen-rs --backend metal --scene coastal-villa \
  --viewpoint scenes/coastal-water-view.json --samples 512 --bounces 50 \
  --denoise --exr --output renders/coastal-water.png

./target/release/lumen-rs --backend metal --scene coastal-villa \
  --viewpoint scenes/coastal-lamp-view.json --samples 512 --bounces 50 \
  --denoise --exr --output renders/coastal-lamp.png
```

The viewer's **Coastal lighting** controls adjust solar time in 15-minute steps,
azimuth in 15-degree steps, and provide Noon/Sunset presets. They preserve the
camera and restart accumulation after rebuilding the lighting. The previous job
releases its GPU resources before the replacement loads. Rebuilding the full
scene is not instantaneous. F5 saves camera, exposure and coastal lighting; F9
restores them. Older saved camera files remain compatible. The command-line
renderer also writes a `*-view.json` beside each image.

Time follows a fixed late-summer solar arc at latitude 36.55°, with an independent
artistic azimuth override (0° = +Z, 90° = +X). This is local solar time, not a dated
civil-time ephemeris. Day and sunset use different photographed HDR environments;
this is not a continuous atmospheric/weather simulation. Orientation and intensity
affect camera visibility, reflections and indirect illumination together. The
sunset's cloud-obscured horizon has an explicit anchor to avoid selecting a
photographed streetlight as the sun. Its panorama includes a distant photographed
shore outside the main sea-facing view; that background is not navigable geometry.

## Construction and materials

The composition is informed by [MIST/EYRC's Carmel Beach House](https://www.mistarchitects.com/carmelbeachhouse):
stepped timber volumes, deep overhangs, rough stone, inhabited glazed rooms and
terraces opening toward the sea. The pavilions and site are constructed here;
source joinery is extracted from supartwi's **Modern L Courtyard House**. No claim
is made that the entire house is a scanned or externally authored model.

| Element | Construction |
| --- | --- |
| Upper pavilion | x = 3.2…13 m, z = −9.8…−2 m; finished floor y = 0 |
| Lower pavilion | x = −12…−4.3 m, z = −6…3.5 m; floor y = −3.25 m |
| Pool | x = −2.8…0.8 m, z = 1…13 m; floor y = −1.6 m, nominal water y = −0.1 m |
| Lawn | x = 2.4…14 m, z = 2.5…14 m, with individual grass meshes |
| Sea | West of x = −18 m, nominal surface y = −3.4 m |
| Stone | Photographed color/roughness and 16-bit height data; up to 45 mm of actual relief |
| Timber | Separate horizontal boards, recessed joints and small geometric bevels |
| Paving | Individual cut slabs, 6 mm recessed joints, 1.5 mm bevels and shallow height-map relief |

Relief is actual triangle geometry shared by camera rays, shadows and reflections.
The macro normal map is disabled on displaced panels to avoid tilting the same
surface twice. Source maps retain their native resolution. World-scale coverage
is 2.2 m for the wall stone and 1.13 m along the timber grain. Paving instead uses
13 UV windows entirely inside photographed stones: color, roughness and height
stay registered, while the source photograph's grout never crosses a physical slab.
The original 2K maps are unchanged. These are scene calibration choices, not
measured dimensions of the reference property.

The terrace uses approximately 40 cm courses, mixed 40/60/80 cm lengths and fitted
end pieces at least 20 cm long. Course lines continue across the pool, with course
heights balanced at the house, lawn and basin boundaries. The 35 cm pool coping
has 45-degree miter cuts at all four corners, a nearly flush top and a continuous
recessed mortar bed. Parapet caps and lawn stepping stones use the same closed
stone meshes. Slabs have restrained color/roughness variation, submillimeter level
variation and 1.8 mm peak-to-peak height-map relief; they are not randomly tilted.
The previously missing terrace beneath the upper pavilion's outdoor seating is
filled. Joint separation and mixed natural-stone tones follow the construction
principles in [Stonemarket's paving guidance](https://www.stonemarket.co.uk/faqs);
the actual pattern is authored for this scene.

Furniture includes the complete **Reni Lounge Chair** by Duy Ngo and **Sun Lounger**
by Dal Roron, plus Poly Haven sofas, chairs, tables, cabinet, tea set and plants.
Reni's woven straps are geometry, not a printed weave. Material color, roughness
and tangent normals from the authored chair/lounger node graphs are baked at 4K
and 2K respectively, without illumination. Trees retain the source mesh; age,
proportions and rotation vary. No distance-based mesh LOD is used in final renders.
[Credits](../assets/CREDITS.md), [CC0 source manifest](../assets/models/coastal-sources.json)
and [local-only source manifest](../assets/models/coastal-local-sources.json) record
origins and modifications.

![Original scene footprints](coastal-villa-plan.svg)

## Six underwater lights and water transport

Three luminaires sit on each long wall, at z = 3, 7 and 11 m, 55 cm below the
nominal water surface. Each has a 27 cm metal bezel, recessed emitting aperture,
mounting screws and an optical cover. They emit actual radiance:
the renderer samples the apertures for direct lighting and traces reflected,
refracted and scattered paths. Their recesses shape the broad light distribution.
No light cone, glow decal or caustic image is projected onto the basin.

Water is a closed dielectric with IOR 1.333 and RGB Beer–Lambert absorption
(0.22, 0.045, 0.018) per meter. The cover uses the thin parallel-plate approximation
with relative glass/water IOR 1.52 / 1.333; it does not model a curved optical lens.
A participating medium adds slightly varying suspended-particle concentration:
extinction majorant 0.075 per meter, density in [0.75, 1], albedo (0.98, 0.99, 1.0),
and Henyey–Greenstein anisotropy 0.65. The resulting average extinction is about
0.066 per meter, up from 0.045. Concentration has an 8 mm correlation length;
this is not a particle diameter. The medium represents the aggregate optical
effect of unresolved particles, rather than drawing luminous specks or applying
an image blur. It keeps the mosaic visible and reflections sharp while softening
the light within the water. These are artistic clarity settings, not a measured
sample of pool water.

The medium binds to the water material in the nested dielectric stack. Scattering
is inactive in air, including air below a wave's bounding box. Dissolved absorption
is applied up to a sampled collision and along direct-light connections; particle
extinction is sampled separately. The same implementation runs on CPU and Metal.
The methods follow [volume transmittance](https://www.pbr-book.org/4ed/Volume_Scattering/Transmittance)
and [volume scattering transport](https://www.pbr-book.org/4ed/Light_Transport_II_Volume_Rendering/Volume_Scattering_Integrators).
A JSON scene can opt into this with `medium.dielectric`, the zero-based index of
its closed dielectric material; omitting it retains air/fog behavior. Optional
`medium.suspension` accepts `correlation_length` (meters) and `contrast` (0–1).
It cannot be combined with cloud `noise_scale`. For example:

```json
"suspension": { "correlation_length": 0.008, "contrast": 0.25 }
```

Delta tracking samples real particle collisions. Shadow transmittance uses
[residual ratio tracking](https://www.pbr-book.org/4ed/Light_Transport_II_Volume_Rendering/Exercises):
the uniform component is integrated analytically and only concentration variation
is sampled. Both CPU and Metal use the same density and estimator, within the
existing 64-byte medium layout.

Three floating opal-white globes (32, 36 and 40 cm diameter) have non-emissive
plastic domes above opaque, submerged molded hulls. Seven LED chip apertures
inside each lamp illuminate the diffuser through actual light transport. The
assembly includes a reflector, circuit board, ceramic packages, a thicker
diffuser lip, a molded joint and a ballast foot. The cap and sealed deck keep
the transmitting dome and its cavity above the water. The visible shell can
reflect external light and develops a brightness gradient from its internal LEDs;
it no longer bypasses surface shading as an emissive white sphere.
Six LED packages face outward and slightly upward; the central upward-facing
package runs at half their radiance. This produces soft, broad bright areas in
the lower diffuser without exposing clear views of individual chips.

The opal material uses the engine's thin diffuse-transmission BSDF, similar to
the [Blender Translucent BSDF](https://docs.blender.org/manual/en/4.3/render/shader_nodes/shader/translucent.html).
This is an effective thin-wall model, not a volumetric plastic BSSRDF or a
measured manufacturer's material. The submerged lower cap is opaque.

Each hull meets a 2.5 mm raised meniscus with a 3 mm decay length. The water mesh
is refined locally eightfold at the contact ring and stitched to the surrounding
grid without cracks or overlapping water surfaces. Gentle 1.8 mm ripples have
roughly 21–24 cm wavelengths and a 48 cm falloff radius. Their gravity-capillary
phase changes with water time. Displacement and normals belong to the closed
water mesh, so reflections and refractions respond to the same geometry.
The contact profile and immersion are an authored, frozen optical snapshot,
not a coupled buoyancy or live fluid simulation. No glow or reflection overlays
are used. The close-up camera is saved in `scenes/coastal-lamp-view.json`.

The blue basin and gold dolphin use individual 4 cm tesserae with recessed grout,
small height/color variations and beveled edges. The gold is metallic. The tiled
steps and coping have actual thickness. A deterministic sum of directional gravity
waves displaces the 384 × 384 water grid and computes its normals. The ocean uses
a displaced near field and a distant continuation inside one closed boundary.
This is static optical geometry, not a fluid simulation.

## Validation and limits

For a difficult small light or reflection, refine its actual camera samples
without restarting the whole image. After producing a uniform base render with
`--denoise --exr`, keep the scene unchanged and use a new output name:

```bash
CARGO_HOME=/tmp/lumen-cargo cargo run --release --example refine_region -- \
  renders/coastal-water.png 1040 450 96 80 4096 renders/coastal-water-refined.png
```

The tool loads the saved camera and raw linear EXR, renders the selected pixels
at the higher sample count, and denoises the entire assembled image. It preserves
the original pixel footprints and lens, writes a new raw EXR, and records the
region and both sample budgets in the JSON sidecar. It accepts a uniform base
render only; adaptive and already-refined inputs are rejected because their
per-pixel sample history is not stored in the standard EXR. The original image
is retained. Both geometry and materials must match the base render.

The underwater regression compares combined absorption against an analytic
Beer–Lambert reference, verifies that air remains clear, and compares CPU/Metal
transport with scattering enabled and disabled. It includes real water IOR and
keeps the 64-byte medium layout. `scripts/check-metal.sh` runs these alongside the
existing texture, water, cloud, traversal and batching checks.

Saved preview PNGs are denoised; raw PNG and scene-linear EXR outputs are preserved
locally. At low sample counts denoising can erase fine grout, fiber and caustic
detail. Full HD alone does not establish convergence or photorealism. The JSON
beside a render records settings, timing and invalid-sample count.

There is still no dedicated caustic solver or HDR environment importance sampler.
Ordinary path tracing can converge slowly on small emitters behind specular
interfaces. The Cycles snapshot exporter currently rejects participating media
rather than exporting an inequivalent clear-water scene. No claim of equal
quality to the reference photograph, perfect caustics or market-leading speed is
made by these previews.
