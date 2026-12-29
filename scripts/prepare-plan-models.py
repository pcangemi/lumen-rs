"""Download and convert the real models that apartment plans refer to.

Lighting environments of assets/environments/sources.json that name a `directory`,
and the scanned or procedural surfaces of assets/textures/surfaces.json, are downloaded
as well.

Run with Blender --background --disable-autoexec --python-exit-code 1
--python scripts/prepare-plan-models.py [-- id id ...]; without ids, everything.

assets/models/plan-models.json lists every model with its source, license and
checksum. Downloads and converted files stay in .runtime: IKEA viewer assets and
BlenderKit royalty-free files are not redistributed in Git. Records without a
`download` entry are already part of the repository and are skipped.

Meshes are never resized. They keep the author's geometry unless the manifest says
otherwise: `subdivision` caps the levels of smoothing modifiers saved in the source,
and `max_triangles` simplifies a mesh too dense for a whole apartment. A material whose sockets link
straight to images keeps those pixels; any other node graph is evaluated, without
lighting, into textures on a new non-overlapping UV layer. Units are metres, Y up,
base at Y=0, centred in XZ, front facing +Z.

Optional manifest fields: `objects`/`skip_objects` choose parts of a source file,
`source_rotation` turns a model that was authored lying down (XYZ degrees, Blender
axes), `materials` sets values a node graph cannot express here, and `cutout` opens
a worktop for an inset sink, as an installer would. `shorten` takes whole sections out
of a product sold in several lengths, such as the ribs of a radiator. `file` names the downloaded file
when several records are cut from one, and `include` lists the textures of a source
that is split into several files. Inside `materials`, `images` names the texture nodes
to use unchanged, `uv_scale` the number of times they repeat over the UV layer, `dye`
the mean linear colour given to the colour image while keeping its light and dark
threads, and `directx` a normal map whose green channel points down. `without` names
texture nodes to replace with white, such as shadows drawn in corners, which the
renderer computes itself. `tile` evaluates a node graph once on the square that its
image repeats, instead of spreading one texture over the whole model: a fabric keeps
its threads. It is `true`, or the name of the texture node that repeats. `regions` gives
the triangles inside a box of the finished model their own values, for sources that
paint a lampshade and its foot with one material: `roughness`, `translucency`, or a
`picture` to put behind the glass of a frame, fitted to its visible `window`.

Three material values have no standard MTL key and are written as extra ones:
`thin 1` marks panes to treat as thin sheets instead of solid refractive glass,
`translucency` is the share of light a fabric scatters through to its other side, and
`openness` the share that passes straight between its threads.
"""
import hashlib
import json
import math
import sys
import time
import urllib.error
import urllib.request
import uuid
import zipfile
from pathlib import Path

import bpy
import numpy as np
from mathutils import Euler

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = ROOT / 'assets/models/plan-models.json'
ENVIRONMENTS = ROOT / 'assets/environments/sources.json'
SURFACES = ROOT / 'assets/textures/surfaces.json'
GRAINS = ROOT / 'assets/textures/grains.json'
GRAIN_SIZE = 1024
HEADERS = {'User-Agent': 'Lumen asset preparation'}
# The renderer keeps 4 bytes per texel: a 2048 px map costs 16 MiB, a 4096 px one 64 MiB.
# Records set `texture_size` for small objects (less) and rugs or large pieces (4096).
TEXTURE_SIZE = 2048


def fetch(url, headers):
    """Wait as long as the server asks when it limits requests."""
    for _ in range(4):
        try:
            return urllib.request.urlopen(urllib.request.Request(url, headers=headers), timeout=120)
        except urllib.error.HTTPError as error:
            if error.code != 429:
                raise
            time.sleep(int(error.headers.get('retry-after', 45)) + 1)
    raise RuntimeError(f'Still rate limited: {url}')


def obtain(label, url, path, digest):
    """Download a file unless it is already there, and check it against its hash either way."""
    if not path.exists():
        with fetch(url, HEADERS) as response:
            data = response.read()
        check(label, data, digest)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
    check(label, path.read_bytes(), digest)
    return path


def inside(folder, relative, label):
    """Path of a file named by a manifest, which may not leave its folder."""
    path = folder / relative
    if not path.resolve().is_relative_to(folder.resolve()):
        raise ValueError(f'{label}: {relative} leaves {folder}')
    return path


def restore_environment(entry):
    folder = inside(ROOT, entry['directory'], entry['name'])
    path = inside(folder, entry['file'], entry['name'])
    obtain(entry['name'], entry['url'], path, entry['sha256'])
    print(f'{entry["name"]}: {path.relative_to(ROOT)}')


def restore_surface(surface):
    """Maps are separate downloads, or chosen members of one archive."""
    for target, source in surface.get('files', {}).items():
        obtain(surface['id'], source['url'], inside(ROOT, target, surface['id']), source['sha256'])
    archive = surface.get('archive')
    if archive:
        targets = {inside(ROOT, t, surface['id']): m for t, m in archive['members'].items()}
        path = next(iter(targets)).parent / 'source.zip'
        obtain(surface['id'], archive['url'], path, archive['sha256'])
        with zipfile.ZipFile(path) as members:
            for target, member in targets.items():
                target.write_bytes(members.read(member))
    print(f'{surface["id"]}: ready')


def pixels_of(path):
    """Stored values of an image, resized to the size of a grain."""
    image = bpy.data.images.load(str(path))
    image.colorspace_settings.name = 'Non-Color'
    image.scale(GRAIN_SIZE, GRAIN_SIZE)
    values = np.empty(GRAIN_SIZE * GRAIN_SIZE * 4, dtype=np.float32)
    image.pixels.foreach_get(values)
    bpy.data.images.remove(image)
    return values.reshape(GRAIN_SIZE, GRAIN_SIZE, 4)


def restore_grain(grain):
    """One image per grain: relief in red and green, lightness around one half in blue."""
    source = ROOT / '.runtime/source-assets/grains' / grain['id']
    maps = {}
    for name, entry in grain['maps'].items():
        maps[name] = inside(ROOT, entry['path'], grain['id']) if 'path' in entry else obtain(
            grain['id'], entry['url'], source / (name + '.jpg'), entry['sha256'])
    color = to_linear(pixels_of(maps['color'])[..., :3]) @ np.array([0.2126, 0.7152, 0.0722])
    # Large stains would show the repetition: keep what is finer than an eighth of the image.
    spectrum = np.fft.fft2(color)
    frequency = np.fft.fftfreq(GRAIN_SIZE) * GRAIN_SIZE
    distance = np.hypot(*np.meshgrid(frequency, frequency))
    broad = np.fft.ifft2(spectrum * np.exp(-(distance / 8) ** 2)).real
    tone = np.clip(color / np.maximum(broad, 1e-3) * 0.5, 0, 1)
    packed = np.ones((GRAIN_SIZE, GRAIN_SIZE, 4), dtype=np.float32)
    packed[..., :2] = pixels_of(maps['normal'])[..., :2]
    # Fabrics scanned on a slope lean on one side: centre the relief.
    packed[..., :2] += 0.5 - packed[..., :2].mean(axis=(0, 1))
    packed[..., 2] = tone
    target = inside(ROOT, grain['file'], grain['id'])
    target.parent.mkdir(parents=True, exist_ok=True)
    image = bpy.data.images.new(grain['id'], GRAIN_SIZE, GRAIN_SIZE)
    image.colorspace_settings.name = 'Non-Color'
    image.pixels.foreach_set(np.clip(packed, 0, 1).ravel())
    image.filepath_raw, image.file_format = str(target), 'PNG'
    image.save()
    print(f'{grain["id"]}: relief {packed[..., :2].std():.3f}, tone {tone.std() * 2:.3f}')


def restore(record):
    """Return the source file, downloaded once and always checked against its hash."""
    suffix = '.glb' if record['source'] == 'IKEA' else '.blend'
    name = record.get('file', record['id'])
    folder = ROOT / '.runtime/source-assets/plan'
    path = folder / (name + suffix)
    if 'include' in record:
        path = folder / name / (name + suffix)
        for relative, part in record['include'].items():
            obtain(record['id'], part['url'], inside(path.parent, relative, record['id']), part['sha256'])
    url = record['download']
    if record['source'] == 'BlenderKit' and not path.exists():
        # The public endpoint asks for a scene UUID, including for free assets.
        with fetch(f'{url}?scene_uuid={uuid.uuid4()}', HEADERS) as response:
            url = json.load(response)['filePath']
    return obtain(record['id'], url, path, record['sha256'])


def restore_picture(record, picture):
    folder = ROOT / '.runtime/source-assets/pictures'
    return obtain(record['id'], picture['url'], inside(folder, picture['file'], record['id']), picture['sha256'])


def check(label, data, expected):
    digest = hashlib.sha256(data).hexdigest()
    if digest != expected:
        raise ValueError(f'{label}: checksum {digest} differs from the manifest; '
                         'review the source before updating it')


def open_source(record, path):
    if path.suffix == '.glb':
        bpy.ops.wm.read_factory_settings(use_empty=True)
        bpy.ops.import_scene.gltf(filepath=str(path))
    else:
        bpy.ops.wm.open_mainfile(filepath=str(path), use_scripts=False)
    wanted = record.get('objects')
    objects = [o for o in bpy.context.scene.objects
               if o.type in {'MESH', 'CURVE'} and not o.hide_render and not o.hide_viewport
               and (wanted is None or o.name in wanted)]
    skipped = set(record.get('skip_objects', []))
    objects = [o for o in objects if o.name not in skipped]
    if not objects:
        raise ValueError(f'{record["id"]}: no visible geometry')
    for modifier in (m for o in objects for m in o.modifiers if m.type == 'SUBSURF'):
        modifier.levels = min(modifier.levels, record.get('subdivision', modifier.levels))
    if 'max_triangles' in record:
        count = sum(len(p.vertices) - 2 for m in to_meshes(objects) for p in m.polygons)
        if count > record['max_triangles']:
            for obj in (o for o in objects if o.type == 'MESH'):
                modifier = obj.modifiers.new('lumen', 'DECIMATE')
                modifier.ratio = record['max_triangles'] / count
    return objects


def to_meshes(objects):
    """Evaluate modifiers and collection instances into plain world-space meshes."""
    graph = bpy.context.evaluated_depsgraph_get()
    names = {o.name for o in objects}
    meshes = []
    for instance in graph.object_instances:
        source = instance.object
        owner = instance.parent if instance.is_instance else source
        if owner.original.name not in names or source.type not in {'MESH', 'CURVE'}:
            continue
        mesh = bpy.data.meshes.new_from_object(source, preserve_all_data_layers=True, depsgraph=graph)
        mesh.transform(instance.matrix_world)
        if instance.matrix_world.is_negative:
            mesh.flip_normals()
        if len(mesh.polygons):
            meshes.append(mesh)
    return meshes


def surface(record, material):
    """Return the Principled node that drives a material and its output node."""
    if not material or not material.use_nodes:
        return None, None
    output = next((n for n in material.node_tree.nodes
                   if n.type == 'OUTPUT_MATERIAL' and n.is_active_output), None)
    if not output or not output.inputs['Surface'].is_linked:
        return None, None
    node = output.inputs['Surface'].links[0].from_node
    if node.type == 'BSDF_PRINCIPLED':
        return node, output
    named = record.get('materials', {}).get(material.name, {}).get('shader')
    if named:
        return material.node_tree.nodes[named], output
    return None, output


def direct_source(socket):
    """Image and channel that feed a socket unchanged through the mesh's own UV map."""
    if not socket.is_linked:
        return None
    link, channel = socket.links[0], None
    if link.from_node.type in {'SEPARATE_COLOR', 'SEPRGB'}:
        channel = list(link.from_node.outputs).index(link.from_socket)
        if not link.from_node.inputs[0].is_linked:
            return None
        link = link.from_node.inputs[0].links[0]
    node = link.from_node
    if node.type != 'TEX_IMAGE' or not node.image or not len(node.image.pixels):
        return None
    if link.from_socket.name == 'Alpha':
        channel = 3
    return (node.image, channel) if follows_uv(node.inputs['Vector']) else None


def follows_uv(vector):
    """Whether an image is laid out by the mesh's UV map, without scale, offset or rotation."""
    if not vector.is_linked:
        return True
    link = vector.links[0]
    node = link.from_node
    if node.type == 'REROUTE':
        return follows_uv(node.inputs[0])
    if node.type == 'MAPPING':
        offsets = [*node.inputs['Location'].default_value, *node.inputs['Rotation'].default_value,
                   *(s - 1 for s in node.inputs['Scale'].default_value)]
        return max(map(abs, offsets)) < 1e-6 and not any(i.is_linked for i in node.inputs[1:]) \
            and follows_uv(node.inputs['Vector'])
    return node.type == 'UVMAP' or (node.type == 'TEX_COORD' and link.from_socket.name == 'UV')


def direct_normal(shader):
    socket = shader.inputs['Normal']
    node = socket.links[0].from_node if socket.is_linked else None
    if node and node.type == 'NORMAL_MAP' and not node.inputs['Strength'].is_linked \
            and abs(node.inputs['Strength'].default_value - 1) < 1e-3:
        return direct_source(node.inputs['Color'])
    return None


def write_line(key, map_key, target, constant):
    """MTL lines for one input, as a value when the whole map holds a single one."""
    color = key == 'Kd'
    if constant is not None:
        return [f'{key} ' + ' '.join(f'{c:.4g}' for c in (constant if color else constant[:1]))]
    return [f'{key} 1 1 1' if color else f'{key} 1', f'{map_key} {target.name}']


def uniform(pixels):
    """Mean of the covered pixels when they hardly vary, otherwise None."""
    covered = pixels[pixels[:, 3] > 0.5][:, :3]
    if not len(covered):
        raise ValueError('Baked map covers no surface')
    return covered.mean(axis=0) if np.ptp(covered, axis=0).max() < 0.012 else None


def to_linear(values):
    return np.where(values <= 0.04045, values / 12.92, ((values + 0.055) / 1.055) ** 2.4)


def dyed(rgb, dye):
    """Linear colors given another mean, with their light and dark threads."""
    light = rgb @ np.array([0.2126, 0.7152, 0.0722])
    return np.clip((light / light.mean())[..., None] * np.array(dye), 0, 1)


def to_stored(rgb):
    return np.where(rgb <= 0.0031308, rgb * 12.92, 1.055 * rgb ** (1 / 2.4) - 0.055)


def save_image(source, target, color, size, dye=None, directx=False):
    """Copy one source image, halved until it fits; return its value if it is uniform."""
    image, channel = source
    width, height = image.size
    pixels = np.empty(len(image.pixels), dtype=np.float32)
    image.pixels.foreach_get(pixels)
    pixels = pixels.reshape((height, width, 4))
    if channel is not None:
        pixels[:, :, :3] = pixels[:, :, channel:channel + 1]
    pixels[:, :, 3] = 1.0
    while max(width, height) > size:
        width, height = width // 2, height // 2
        pixels = pixels[:height * 2, :width * 2]
        pixels = pixels.reshape((height, 2, width, 2, 4)).mean(axis=(1, 3))
    if dye is not None:
        pixels[:, :, :3] = to_stored(dyed(to_linear(pixels[:, :, :3]), dye))
    if directx:
        pixels[:, :, 1] = 1 - pixels[:, :, 1]
    constant = uniform(pixels.reshape((-1, 4)))
    if constant is not None:
        return to_linear(constant) if color else constant
    write_image(pixels, width, height, target, color)
    return None


def write_image(pixels, width, height, target, color):
    """Save stored values as eight-bit PNG: more bits only cost memory when rendering."""
    # A fresh buffer forces real PNG encoding instead of the packed source bytes.
    copy = bpy.data.images.new(target.stem, width=width, height=height)
    copy.colorspace_settings.name = 'sRGB' if color else 'Non-Color'
    copy.pixels.foreach_set(pixels.ravel())
    copy.filepath_raw = str(target)
    copy.file_format = 'PNG'
    copy.save()
    bpy.data.images.remove(copy)


def bake(material, objects, output, socket, target, size, shader=None, samples=1, dye=None):
    """Evaluate one node graph on the mesh UVs, with no light in the result."""
    nodes, links = material.node_tree.nodes, material.node_tree.links
    width, height = size if isinstance(size, tuple) else (size, size)
    image = bpy.data.images.new(target.stem, width=width, height=height, alpha=True,
                                float_buffer=True)
    color = target.stem.endswith('color')
    image.colorspace_settings.name = 'sRGB' if color else 'Non-Color'
    texture = nodes.new('ShaderNodeTexImage')
    texture.image = image
    nodes.active = texture
    original = output.inputs['Surface'].links[0].from_socket
    emission = None
    if socket is not None:
        emission = nodes.new('ShaderNodeEmission')
        links.new(socket.links[0].from_socket, emission.inputs['Color'])
        links.new(emission.outputs[0], output.inputs['Surface'])
    elif shader:
        links.new(shader.outputs[0], output.inputs['Surface'])
    spare = bpy.data.images.new('spare', 4, 4)
    others = []
    for other in {s.material for o in objects for s in o.material_slots if s.material}:
        if other != material and other.use_nodes:
            node = other.node_tree.nodes.new('ShaderNodeTexImage')
            node.image = spare
            other.node_tree.nodes.active = node
            others.append((other, node))
    scene = bpy.context.scene
    scene.render.engine = 'CYCLES'
    scene.cycles.device = 'CPU'
    scene.cycles.samples = samples
    scene.render.threads_mode = 'FIXED'
    scene.render.threads = 3
    bpy.ops.object.select_all(action='DESELECT')
    for obj in objects:
        obj.select_set(True)
    bpy.context.view_layer.objects.active = objects[0]
    bpy.ops.object.bake(type='NORMAL' if socket is None else 'EMIT', use_clear=True, margin=8,
                        normal_space='TANGENT')
    pixels = np.empty(len(image.pixels), dtype=np.float32)
    image.pixels.foreach_get(pixels)
    constant = uniform(pixels.reshape((-1, 4)))
    if constant is None:
        # Float images hold linear colors.
        if color:
            rgb = np.clip(pixels.reshape((-1, 4))[:, :3], 0, 1)
            pixels.reshape((-1, 4))[:, :3] = to_stored(rgb if dye is None else dyed(rgb, dye))
        write_image(pixels, width, height, target, color)
    links.new(original, output.inputs['Surface'])
    if emission:
        nodes.remove(emission)
    nodes.remove(texture)
    for other, node in others:
        other.node_tree.nodes.remove(node)
    bpy.data.images.remove(image)
    bpy.data.images.remove(spare)
    return constant


def upstream(socket):
    """Nodes that feed a socket, the nearest first."""
    for link in socket.links:
        yield link.from_node
        for other in link.from_node.inputs:
            yield from upstream(other)


def tile(objects, material, shader, cap, chosen):
    """A sheet that shows one repetition of the image of a material, at its real size.

    Returns it with the size of its texture, and the matrix from the mesh UVs to the tile.
    """
    inputs = [shader.inputs[name] for name in ('Base Color', 'Normal', 'Roughness')]
    image = next(n for i in inputs for n in upstream(i)
                 if n.type == 'TEX_IMAGE' and n.image and chosen in (True, n.name))
    turn, shift = np.eye(2), np.zeros(2)
    mapping = next((n for n in upstream(image.inputs['Vector']) if n.type == 'MAPPING'), None)
    if mapping:
        if mapping.vector_type != 'POINT' or any(mapping.inputs[k].is_linked for k in ('Rotation',)):
            raise ValueError(f'{material.name}: this mapping cannot be repeated')
        scale = mapping.inputs['Scale']
        # One value linked to the three scales is the usual way to zoom.
        scale = [scale.links[0].from_node.outputs[0].default_value] * 2 if scale.is_linked \
            else scale.default_value[:2]
        angle = mapping.inputs['Rotation'].default_value[2]
        turn = np.array([[math.cos(angle), -math.sin(angle)], [math.sin(angle), math.cos(angle)]]) @ np.diag(scale)
        if not mapping.inputs['Location'].is_linked:
            shift = np.array(mapping.inputs['Location'].default_value[:2])
    # Metres for one unit of the mesh UVs, which sets the slope of reliefs.
    surface = covered = 0
    for mesh in to_meshes(objects):
        layer = next(l for l in mesh.uv_layers if l.active_render)
        for polygon in mesh.polygons:
            if name_of(mesh, polygon.material_index) == material.name:
                corners = np.array([layer.data[i].uv for i in polygon.loop_indices])
                x, y = corners[:, 0], corners[:, 1]
                covered += abs(x @ np.roll(y, -1) - y @ np.roll(x, -1)) / 2
                surface += polygon.area
    metres = math.sqrt(surface / covered)
    square = np.array([[0, 0], [1, 0], [1, 1], [0, 1]], float)
    raw = (square - shift) @ np.linalg.inv(turn).T
    sheet = bpy.data.meshes.new('tile')
    order = [0, 1, 2, 3] if np.linalg.det(turn) > 0 else [3, 2, 1, 0]
    sheet.from_pydata([(*(p * metres), 0) for p in raw], [], [order])
    layers = {l.name: l.active_render for o in objects if o.type == 'MESH' for l in o.data.uv_layers}
    for name, renders in [*list(layers.items())[:7], ('lumen', False)]:
        layer = sheet.uv_layers.new(name=name)
        for loop, corner in zip(layer.data, order):
            loop.uv = square[corner] if name == 'lumen' else raw[corner]
        layer.active_render = renders or layer.active_render
    sheet.uv_layers.active = sheet.uv_layers['lumen']
    sheet.materials.append(material)
    holder = bpy.data.objects.new('tile', sheet)
    bpy.context.scene.collection.objects.link(holder)
    # Finer than an eighth of a millimetre shows in no photograph of a room.
    sides = [np.linalg.norm(raw[k] - raw[0]) * metres for k in (1, 3)]
    fine = [2 ** math.ceil(math.log2(side / 0.000125)) for side in sides]
    size = tuple(max(64, min(cap, own, f)) for own, f in zip(image.image.size, fine))
    print(f'{material.name}: {size[0]} x {size[1]} px repeated every '
          f'{sides[0] * 100:.1f} x {sides[1] * 100:.1f} cm', flush=True)
    return holder, size, np.column_stack([turn, shift])


def unwrap(objects, material):
    """Give baked materials their own UV layer: the original one may tile or overlap."""
    bpy.ops.object.select_all(action='DESELECT')
    for obj in objects:
        if obj.type == 'CURVE':
            bpy.context.view_layer.objects.active = obj
            obj.select_set(True)
            bpy.ops.object.convert(target='MESH')
        obj.data = obj.data.copy() if obj.data.users > 1 else obj.data
        layers = obj.data.uv_layers
        if 'lumen' not in layers:
            if len(layers) == 8:  # The most Blender allows; keep the one that renders.
                layers.remove(next(l for l in layers if not l.active_render))
            layers.new(name='lumen')
        layers.active = layers['lumen']
        for polygon in obj.data.polygons:
            polygon.select = obj.material_slots[polygon.material_index].material == material
        obj.select_set(True)
    bpy.context.view_layer.objects.active = objects[0]
    # With vertices selected, faces of another material between them would be unwrapped too,
    # and leave the texture already baked for them.
    bpy.context.tool_settings.mesh_select_mode = (False, False, True)
    bpy.ops.object.mode_set(mode='EDIT')
    bpy.ops.uv.smart_project(angle_limit=math.radians(66), island_margin=0.004)
    bpy.ops.object.mode_set(mode='OBJECT')


def convert_material(record, material, index, objects, output_dir):
    """Return MTL lines and the UV layer the textures refer to (None: the original)."""
    lines = [f'newmtl material_{index}']
    name = material.name if material else ''
    override = record.get('materials', {}).get(name, {})
    shader, output = surface(record, material)
    for node in override.get('without', []):
        for link in [l for o in material.node_tree.nodes[node].outputs for l in o.links]:
            socket = link.to_socket
            material.node_tree.links.remove(link)
            socket.default_value = (1, 1, 1, 1) if socket.type == 'RGBA' else 1
    if override.get('glass', bool(shader) and transmissive(shader)):
        tint = override.get('color') or (shader.inputs['Base Color'].default_value[:3] if shader else (1, 1, 1))
        return lines + ['Kd ' + ' '.join(f'{c:.6g}' for c in tint), 'd 0', 'Ni 1.5',
                        *(['thin 1'] if override.get('thin') else []), ''], None
    lines += [f'{key} {override[key]}' for key in ('translucency', 'openness') if key in override]
    if not shader:
        if 'color' not in override:
            raise ValueError(f'{record["id"]}: material {name!r} is not a Principled surface; '
                             'review it and describe it under "materials" in the manifest')
        return lines + ['Kd ' + ' '.join(f'{c:.6g}' for c in override['color']),
                        f'Pr {override.get("roughness", 0.5)}', f'Pm {override.get("metallic", 0)}', ''], None
    sockets = [(shader.inputs[socket], key, map_key, suffix) for socket, key, map_key, suffix in [
        ('Base Color', 'Kd', 'map_Kd', 'color'), ('Roughness', 'Pr', 'map_Pr', 'roughness'),
        ('Metallic', 'Pm', 'map_Pm', 'metallic')] if suffix not in override]
    # Images named in the manifest are used as they are, whatever nodes stand after them.
    named = {suffix: (material.node_tree.nodes[node].image, None)
             for suffix, node in override.get('images', {}).items()}
    normal = 'normal' in named or (shader.inputs['Normal'].is_linked and not override.get('flat'))
    must_bake = any(s.is_linked and suffix not in named and not direct_source(s) for s, _, _, suffix in sockets) \
        or (normal and 'normal' not in named and not direct_normal(shader))
    size = record.get('texture_size', TEXTURE_SIZE)
    layer, samples = None, 1
    if override.get('tile'):
        must_bake, samples = True, 4
        sheet, size, layer = tile(objects, material, shader, size, override['tile'])
        objects = [sheet]
    elif must_bake:
        unwrap(objects, material)
        layer = 'lumen'
    for suffix, key in [('color', 'Kd'), ('roughness', 'Pr'), ('metallic', 'Pm')]:
        if suffix in override:
            value = override[suffix]
            lines.append(f'{key} ' + (' '.join(map(str, value)) if suffix == 'color' else str(value)))
    for socket, key, map_key, suffix in sockets:
        value = socket.default_value
        if not socket.is_linked and suffix not in named:
            lines.append(f'{key} ' + (' '.join(f'{c:.6g}' for c in value[:3]) if suffix == 'color'
                                      else f'{value:.6g}'))
            continue
        target = output_dir / f'{index}-{suffix}.png'
        if must_bake:
            constant = bake(material, objects, output, socket, target, size, shader, samples,
                            override.get('dye') if suffix == 'color' else None)
        else:
            constant = save_image(named.get(suffix) or direct_source(socket), target, suffix == 'color', size,
                                  override.get('dye') if suffix == 'color' else None)
        lines += write_line(key, map_key, target, constant)
    if normal:
        target = output_dir / f'{index}-normal.png'
        if must_bake:
            constant = bake(material, objects, output, None, target, size, shader, samples)
        else:
            constant = save_image(named.get('normal') or direct_normal(shader), target, False, size,
                                  directx=override.get('directx', False))
        if constant is None:
            lines.append(f'norm {target.name}')
    alpha = shader.inputs.get('Alpha')
    if override.get('tile'):
        if alpha.is_linked and not override.get('opaque'):
            target = output_dir / f'{index}-alpha.png'
            if bake(material, objects, output, alpha, target, size, shader, samples) is None:
                lines.append(f'map_d {target.name}')
        bpy.data.objects.remove(sheet)
        return lines + [''], layer
    if 'alpha' in named or (alpha and alpha.is_linked and not override.get('opaque')):
        source = named.get('alpha') or direct_source(alpha)
        if source is None or must_bake:
            raise ValueError(f'{record["id"]}: material {name!r} has a computed opacity; '
                             'set "opaque" or "glass" after reviewing it')
        pixels = np.empty(len(source[0].pixels), dtype=np.float32)
        source[0].pixels.foreach_get(pixels)
        coverage = pixels.reshape((-1, 4))[:, source[1] or 0]
        # Viewer files describe clear glass and plastic as a faint, even layer. A cutout,
        # such as foliage, is made of holes and solid parts instead.
        if ((coverage > 0.02) & (coverage < 0.98)).mean() > 0.5 and coverage.mean() < 0.5:
            return [lines[0], 'Kd 1 1 1', 'd 0', 'Ni 1.5', 'thin 1', ''], None
        # Many exporters attach an opacity map that is simply white.
        if (coverage < 0.5).mean() > 0.001:
            if save_image((source[0], source[1] or 0), output_dir / f'{index}-alpha.png', False, size) is None:
                lines.append(f'map_d {index}-alpha.png')
    return lines + [''], layer


def transmissive(shader):
    socket = shader.inputs.get('Transmission Weight') or shader.inputs.get('Transmission')
    alpha = shader.inputs.get('Alpha')
    return bool(socket and not socket.is_linked and socket.default_value > 0.5) \
        or bool(alpha and not alpha.is_linked and alpha.default_value < 0.5)


def cut(points, normals, uv, owners, box):
    """Remove the part of a mesh inside an axis-aligned box, splitting triangles on its faces."""
    corners = np.concatenate([points, normals, uv], axis=1).reshape(-1, 3, 8)
    lo, hi = np.array(box['min']), np.array(box['max'])
    near = ((corners[:, :, :3].max(axis=1) > lo) & (corners[:, :, :3].min(axis=1) < hi)).all(axis=1)
    kept, kept_owners = [corners[~near]], [np.asarray(owners)[~near]]
    for triangle, owner in zip(corners[near], np.asarray(owners)[near]):
        inside = list(triangle)
        for axis in range(3):
            for bound, sign in ((lo[axis], 1), (hi[axis], -1)):
                outside, remain = [], []
                for a, b in zip(inside, inside[1:] + inside[:1]):
                    da, db = sign * (a[axis] - bound), sign * (b[axis] - bound)
                    (remain if da >= 0 else outside).append(a)
                    if (da >= 0) != (db >= 0):
                        middle = a + (b - a) * (da / (da - db))
                        remain.append(middle)
                        outside.append(middle)
                for k in range(1, len(outside) - 1):
                    kept.append(np.array([[outside[0], outside[k], outside[k + 1]]]))
                    kept_owners.append([owner])
                inside = remain
                if len(inside) < 3:
                    break
            if len(inside) < 3:
                break
    corners = np.concatenate(kept).reshape(-1, 8)
    return corners[:, :3], corners[:, 3:6], corners[:, 6:], list(np.concatenate(kept_owners))


def divide(record, points, uv, owners, blocks, output_dir):
    """Give parts of a mesh that share one material their own, as `regions` describes them."""
    owners = np.array(owners)
    triangles = points.reshape(-1, 3, 3)
    centers = triangles.mean(axis=1)
    across = np.cross(triangles[:, 1] - triangles[:, 0], triangles[:, 2] - triangles[:, 0])
    # The sides of a frame pass through the same depth as its picture.
    facing = across[:, 2] > 0.9 * np.linalg.norm(across, axis=1)
    for number, region in enumerate(record.get('regions', [])):
        box = region.get('box', {'min': [-math.inf] * 3, 'max': [math.inf] * 3})
        chosen = ((centers >= box['min']) & (centers <= box['max'])).all(axis=1)
        if 'picture' in region:
            chosen &= facing
        if not chosen.any():
            raise ValueError(f'{record["id"]}: region {number} holds no triangle')
        if 'picture' in region:
            corners = np.repeat(chosen, 3)
            plane = points[corners][:, :2]
            middle = (plane.min(axis=0) + plane.max(axis=0)) / 2
            size = np.array(region.get('window', np.ptp(plane, axis=0)))
            name = f'picture-{number}.png'
            source = bpy.data.images.load(str(restore_picture(record, region['picture'])))
            # Trim the reproduction to the shape of the window, as a mount does.
            ratio = source.size[0] / source.size[1] / (size[0] / size[1])
            uv[corners] = 0.5 + (plane - middle) / size * [min(1, 1 / ratio), min(1, ratio)]
            save_image((source, None), output_dir / name, True,
                       record.get('texture_size', TEXTURE_SIZE))
            blocks.append([f'newmtl material_{len(blocks)}', 'Kd 1 1 1', f'map_Kd {name}',
                           f'Pr {region.get("roughness", 0.6)}', 'Pm 0', ''])
            owners[chosen] = len(blocks) - 1
            continue
        for owner in np.unique(owners[chosen]):
            lines = [line for line in blocks[owner][1:]
                     if not ('roughness' in region and line.split(' ')[0] in {'Pr', 'map_Pr'})]
            extra = [f'{key} {region[value]}' for key, value in
                     (('Pr', 'roughness'), ('translucency', 'translucency')) if value in region]
            blocks.append([f'newmtl material_{len(blocks)}', *extra, *lines])
            owners[chosen & (owners == owner)] = len(blocks) - 1
    return uv, owners.tolist()


def export(record, meshes, materials, layers, blocks, output_dir):
    turn = Euler([math.radians(a) for a in record.get('source_rotation', [0, 0, 0])]).to_matrix().to_4x4()
    chunks = []
    for mesh in meshes:
        mesh.transform(turn)
        mesh.calc_loop_triangles()
        count = len(mesh.loop_triangles)
        loops = np.empty(count * 3, np.int64)
        mesh.loop_triangles.foreach_get('loops', loops)
        slots = np.empty(count, np.int64)
        mesh.loop_triangles.foreach_get('material_index', slots)
        vertex = np.empty(len(mesh.loops), np.int64)
        mesh.loops.foreach_get('vertex_index', vertex)
        points = np.empty(len(mesh.vertices) * 3, np.float64)
        mesh.vertices.foreach_get('co', points)
        normals = np.empty(len(mesh.loops) * 3, np.float64)
        mesh.corner_normals.foreach_get('vector', normals)
        owners = [materials.index(name_of(mesh, slot)) for slot in slots]
        uv = np.zeros((count * 3, 2), np.float64)
        baked = np.repeat(np.array([isinstance(layers[o], str) for o in owners], bool), 3)
        original = next((l for l in mesh.uv_layers if l.active_render), None)
        scale = np.repeat(np.array([record.get('materials', {}).get(materials[o], {}).get('uv_scale', 1)
                                    for o in owners], np.float64), 3)[:, None]
        for layer, chosen in ((original, ~baked), (mesh.uv_layers.get('lumen'), baked)):
            if layer:
                values = np.empty(len(mesh.loops) * 2, np.float64)
                layer.data.foreach_get('uv', values)
                values = np.nan_to_num(values).reshape(-1, 2)[loops]
                uv[chosen] = (values * scale if layer is original else values)[chosen]
        for index, frame in enumerate(layers):
            if isinstance(frame, np.ndarray):
                own = np.repeat(np.array(owners) == index, 3)
                uv[own] = uv[own] @ frame[:, :2].T + frame[:, 2]
        chunks.append((points.reshape(-1, 3)[vertex[loops]], normals.reshape(-1, 3)[loops], uv, owners))
    points = np.concatenate([c[0] for c in chunks])[:, [0, 2, 1]] * [1, 1, -1]
    normals = np.concatenate([c[1] for c in chunks])[:, [0, 2, 1]] * [1, 1, -1]
    uv = np.concatenate([c[2] for c in chunks])
    owners = [o for c in chunks for o in c[3]]
    points *= record.get('unit_scale', 1)
    lo, hi = points.min(axis=0), points.max(axis=0)
    origin = np.array([(lo[0] + hi[0]) / 2, lo[1], (lo[2] + hi[2]) / 2])
    points -= origin
    for axis, (start, end) in record.get('shorten', {}).items():
        # Models made of repeated sections: take out whole sections and close the gap.
        k = 'xyz'.index(axis)
        box = {'min': [-math.inf] * 3, 'max': [math.inf] * 3}
        box['min'][k], box['max'][k] = start, end
        points, normals, uv, owners = cut(points, normals, uv, owners, box)
        points[points[:, k] > end - 1e-9, k] -= end - start
        lo, hi = points.min(axis=0), points.max(axis=0)
        points -= [(lo[0] + hi[0]) / 2, lo[1], (lo[2] + hi[2]) / 2]
    if 'cutout' in record:
        points, normals, uv, owners = cut(points, normals, uv, owners, record['cutout'])
    uv, owners = divide(record, points, uv, owners, blocks, output_dir)
    order = np.argsort(owners, kind='stable')
    table, index = np.unique(np.round(np.hstack([points, normals, uv]), 7), axis=0, return_inverse=True)
    index = index.reshape(-1, 3) + 1
    with (output_dir / (record['id'] + '.obj')).open('w') as stream:
        stream.write(f'# {record["product"]}; see source.json\nmtllib {record["id"]}.mtl\n')
        for row in table:
            stream.write('v %.7g %.7g %.7g\nvn %.6g %.6g %.6g\nvt %.7g %.7g\n' % tuple(row))
        current = None
        for face in order:
            if owners[face] != current:
                current = owners[face]
                stream.write(f'usemtl material_{current}\n')
            stream.write('f ' + ' '.join(f'{v}/{v}/{v}' for v in index[face]) + '\n')
    return (hi - lo).tolist(), len(owners), origin


def name_of(mesh, slot):
    material = mesh.materials[slot] if slot < len(mesh.materials) else None
    return material.name if material else None


def convert(record):
    path = restore(record)
    objects = open_source(record, path)
    # Names survive evaluation; evaluated copies do not refer to the original materials.
    materials = list(dict.fromkeys(
        name_of(mesh, p.material_index) for mesh in to_meshes(objects) for p in mesh.polygons))
    output_dir = (ROOT / record['path']).parent
    output_dir.mkdir(parents=True, exist_ok=True)
    blocks, layers = [], []
    for index, name in enumerate(materials):
        material = bpy.data.materials[name] if name else None
        users = [o for o in objects if any(s.material == material for s in o.material_slots)]
        text, layer = convert_material(record, material, index, users or objects, output_dir)
        blocks.append(text)
        layers.append(layer)
    # Evaluate again: unwrapping may have added a UV layer.
    dimensions, triangles, origin = export(record, to_meshes(objects), materials, layers, blocks, output_dir)
    (output_dir / (record['id'] + '.mtl')).write_text('\n'.join(line for block in blocks for line in block))
    # The origin tells how parts cut from one source, such as a door and its frame, fit together.
    report = dict(record, measured_dimensions_m=[round(d, 4) for d in dimensions], triangles=triangles,
                  source_origin_m=[round(float(c), 4) for c in origin],
                  material_names=materials)
    (output_dir / 'source.json').write_text(json.dumps(report, indent=2) + '\n')
    print(f'{record["id"]}: {triangles} triangles, {len(materials)} materials, '
          f'{dimensions[0]:.3f} x {dimensions[1]:.3f} x {dimensions[2]:.3f} m', flush=True)
    if any(abs(a - b) > 0.02 for a, b in zip(dimensions, record['dimensions_m'])):
        raise ValueError(f'{record["id"]}: measured {dimensions}, manifest says {record["dimensions_m"]}')


if __name__ == '__main__':
    wanted = sys.argv[sys.argv.index('--') + 1:] if '--' in sys.argv else None
    records = [r for r in json.loads(MANIFEST.read_text())
               if 'download' in r and (not wanted or r['id'] in wanted)]
    environments = [e for e in json.loads(ENVIRONMENTS.read_text())
                    if 'directory' in e and (not wanted or e['name'] in wanted)]
    surfaces = [s for s in json.loads(SURFACES.read_text())
                if ('files' in s or 'archive' in s) and (not wanted or s['id'] in wanted)]
    grains = [g for g in json.loads(GRAINS.read_text()) if not wanted or g['id'] in wanted]
    if wanted and len(records) + len(environments) + len(surfaces) + len(grains) != len(set(wanted)):
        raise SystemExit('Unknown or repository-provided asset in: ' + ' '.join(wanted))
    for entry in environments:
        restore_environment(entry)
    for surface in surfaces:
        restore_surface(surface)
    for grain in grains:
        restore_grain(grain)
    for record in records:
        convert(record)
