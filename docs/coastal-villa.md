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
| Paving | Photographed color/roughness and up to 4 mm of mesh displacement |

Relief is actual triangle geometry shared by camera rays, shadows and reflections.
The macro normal map is disabled on displaced panels to avoid tilting the same
surface twice. Source maps retain their native resolution. World-scale coverage
is 2.2 m for the stone, 1.5 m for paving and 1.13 m along the timber grain; these
are scene calibration choices, not measured dimensions of the reference property.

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
A homogeneous participating medium adds suspended-particle extinction of
0.045 per meter, albedo (0.98, 0.99, 1.0), and Henyey–Greenstein anisotropy 0.65.
These are deliberately subtle artistic water-clarity settings, not a measured
sample of pool water. The particles scatter forward without concealing the mosaic.

The medium binds to the water material in the nested dielectric stack. Scattering
is inactive in air, including air below a wave's bounding box. Dissolved absorption
is applied up to a sampled collision and along direct-light connections; particle
extinction is sampled separately. The same implementation runs on CPU and Metal.
The methods follow [volume transmittance](https://www.pbr-book.org/4ed/Volume_Scattering/Transmittance)
and [volume scattering transport](https://www.pbr-book.org/4ed/Light_Transport_II_Volume_Rendering/Volume_Scattering_Integrators).
A JSON scene can opt into this with `medium.dielectric`, the zero-based index of
its closed dielectric material; omitting it retains air/fog behavior.

The blue basin and gold dolphin use individual 4 cm tesserae with recessed grout,
small height/color variations and beveled edges. The gold is metallic. The tiled
steps and coping have actual thickness. A deterministic sum of directional gravity
waves displaces the 384 × 384 water grid and computes its normals. The ocean uses
a displaced near field and a distant continuation inside one closed boundary.
This is static optical geometry, not a fluid simulation.

## Validation and limits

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
