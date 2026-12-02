"""Prepare official IKEA product-viewer meshes for the local apartment study.

Run with Blender --background --disable-autoexec --python-exit-code 1
--python scripts/prepare-ikea-assets.py. Source and converted assets stay in
.runtime; IKEA assets are not covered by this repository's MIT license.
No decimation, subdivision, texture resizing or lighting bake is applied.
"""
import hashlib
import json
import struct
import urllib.request
from pathlib import Path

import bpy
import numpy as np
from mathutils import Vector

ROOT = Path(__file__).resolve().parents[1]


def restore(record):
    path = ROOT / '.runtime/source-assets/ikea' / (record['name'] + '.glb')
    path.parent.mkdir(parents=True, exist_ok=True)
    if not path.exists():
        request = urllib.request.Request(record['model_url'], headers={'User-Agent': 'Lumen asset preparation'})
        with urllib.request.urlopen(request, timeout=60) as response:
            data = response.read()
        if hashlib.sha256(data).hexdigest() != record['sha256']:
            raise ValueError('Source changed; review the model before updating its checksum')
        path.write_bytes(data)
    data = path.read_bytes()
    if hashlib.sha256(data).hexdigest() != record['sha256']:
        raise ValueError(f'Checksum mismatch: {path}')
    magic, version, length = struct.unpack_from('<III', data)
    if (magic, version, length) != (0x46546C67, 2, len(data)):
        raise ValueError('Invalid GLB header')
    json_length, kind = struct.unpack_from('<II', data, 12)
    if kind != 0x4E4F534A:
        raise ValueError('Missing GLB JSON chunk')
    gltf = json.loads(data[20:20 + json_length])
    offset = 20 + json_length
    binary_length, kind = struct.unpack_from('<II', data, offset)
    if kind != 0x004E4942:
        raise ValueError('Missing GLB binary chunk')
    return path, gltf, data[offset + 8:offset + 8 + binary_length]


def convert(record):
    source, gltf, binary = restore(record)
    output = ROOT / '.runtime/assets/ikea' / record['name']
    output.mkdir(parents=True, exist_ok=True)
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.import_scene.gltf(filepath=str(source))
    cache = {}

    def texture(info, channel=None):
        if info.get('texCoord', 0) != 0 or info.get('extensions'):
            raise ValueError('Review texture-coordinate mapping before conversion')
        index = info['index']
        key = (index, channel)
        if key in cache:
            return cache[key]
        entry = gltf['textures'][index]
        image_index = entry.get('source', entry.get('extensions', {}).get('EXT_texture_webp', {}).get('source'))
        image = gltf['images'][image_index]
        view = gltf['bufferViews'][image['bufferView']]
        start = view.get('byteOffset', 0)
        suffix = {'image/webp': '.webp', 'image/png': '.png', 'image/jpeg': '.jpg'}[image['mimeType']]
        raw = source.parent / f'{record["name"]}-image-{image_index}{suffix}'
        raw.write_bytes(binary[start:start + view['byteLength']])
        # The glTF importer decodes EXT_texture_webp even when Blender's generic
        # image loader cannot open WebP. Reuse its decoded full-resolution pixels.
        image_name = image.get('name', f'Image_{image_index}')
        loaded = bpy.data.images[image_name]
        if not len(loaded.pixels):
            raise ValueError(f'Missing decoded image: {image_name}')
        loaded.colorspace_settings.name = 'sRGB' if channel == 'color' else 'Non-Color'
        name = f'texture-{index}-{channel if channel is not None else "normal"}.png'
        pixels = np.empty(len(loaded.pixels), dtype=np.float32)
        loaded.pixels.foreach_get(pixels)
        pixels = pixels.reshape((-1, 4))
        if isinstance(channel, int):
            values = pixels[:, channel].copy()
            pixels[:, :3] = values[:, None]
            pixels[:, 3] = 1.0
        # A packed image may save its original WebP bytes even with a .png name.
        # A fresh pixel buffer forces actual PNG encoding, including linear maps.
        target = bpy.data.images.new(name, width=loaded.size[0], height=loaded.size[1])
        target.colorspace_settings.name = loaded.colorspace_settings.name
        target.pixels.foreach_set(pixels.ravel())
        target.filepath_raw = str(output / name)
        target.file_format = 'PNG'
        target.save()
        bpy.data.images.remove(target)
        if (output / name).read_bytes()[:8] != b'\x89PNG\r\n\x1a\n':
            raise ValueError(f'Invalid converted PNG: {name}')
        cache[key] = name
        return name

    materials = []
    for i, material in enumerate(gltf['materials']):
        pbr = material.get('pbrMetallicRoughness', {})
        color = pbr.get('baseColorFactor', [1, 1, 1, 1])
        if color != [1, 1, 1, 1] or material.get('alphaMode', 'OPAQUE') != 'OPAQUE':
            raise ValueError('Review source color factors and opacity before conversion')
        lines = [f'newmtl material_{i}', 'Kd 1 1 1',
                 f'Pr {pbr.get("roughnessFactor", 1)}', f'Pm {pbr.get("metallicFactor", 1)}']
        if 'baseColorTexture' in pbr:
            lines.append('map_Kd ' + texture(pbr['baseColorTexture'], 'color'))
        if 'normalTexture' in material:
            if material['normalTexture'].get('scale', 1) != 1:
                raise ValueError('Review source normal strength before conversion')
            lines.append('norm ' + texture(material['normalTexture']))
        if 'metallicRoughnessTexture' in pbr:
            lines.append('map_Pr ' + texture(pbr['metallicRoughnessTexture'], 1))
            lines.append('map_Pm ' + texture(pbr['metallicRoughnessTexture'], 2))
        # Source AO is deliberately omitted: path tracing computes visibility.
        materials.extend(lines + [''])
    (output / (record['name'] + '.mtl')).write_text('\n'.join(materials))

    objects = [obj for obj in bpy.context.scene.objects if obj.type == 'MESH']
    points = [obj.matrix_world @ vertex.co for obj in objects for vertex in obj.data.vertices]
    lo = Vector(tuple(min(p[k] for p in points) for k in range(3)))
    hi = Vector(tuple(max(p[k] for p in points) for k in range(3)))
    center = Vector(((lo.x + hi.x) / 2, (lo.y + hi.y) / 2, lo.z))
    dimensions = [hi.x - lo.x, hi.z - lo.z, hi.y - lo.y]
    if any(abs(a - b) > 0.035 for a, b in zip(dimensions, record['dimensions_m'])):
        raise ValueError(f'Product dimensions do not match: {dimensions}')
    slots = {m.get('name', f'Material_{i}'): i for i, m in enumerate(gltf['materials'])}
    vertices = {}
    count = 0
    with (output / (record['name'] + '.obj')).open('w') as stream:
        stream.write(f'# IKEA local product study; see source.json\nmtllib {record["name"]}.mtl\n')
        for obj in objects:
            mesh = obj.data
            mesh.calc_loop_triangles()
            normal_matrix = obj.matrix_world.to_3x3().inverted().transposed()
            current = None
            for triangle in mesh.loop_triangles:
                slot = slots[obj.material_slots[triangle.material_index].material.name]
                if slot != current:
                    stream.write(f'usemtl material_{slot}\n')
                    current = slot
                face = []
                for loop_index in triangle.loops:
                    loop = mesh.loops[loop_index]
                    p = obj.matrix_world @ mesh.vertices[loop.vertex_index].co - center
                    n = (normal_matrix @ mesh.corner_normals[loop_index].vector).normalized()
                    uv = mesh.uv_layers.active.data[loop_index].uv
                    key = (p.x, p.z, -p.y, n.x, n.z, -n.y, uv.x, uv.y)
                    index = vertices.get(key)
                    if index is None:
                        index = len(vertices) + 1
                        vertices[key] = index
                        stream.write(f'v {key[0]:.9g} {key[1]:.9g} {key[2]:.9g}\n')
                        stream.write(f'vn {key[3]:.9g} {key[4]:.9g} {key[5]:.9g}\n')
                        stream.write(f'vt {key[6]:.9g} {key[7]:.9g}\n')
                    face.append(index)
                stream.write('f ' + ' '.join(f'{v}/{v}/{v}' for v in face) + '\n')
                count += 1
    expected = sum(gltf['accessors'][p['indices']]['count'] // 3
                   for mesh in gltf['meshes'] for p in mesh['primitives'])
    if count != expected:
        raise ValueError(f'Triangle count changed: {count} != {expected}')
    report = dict(record, measured_dimensions_m=dimensions, triangles=count,
                  coordinates='Y up, metres, floor at Y=0, centered in XZ; source front is +Z',
                  rights='IKEA product-viewer asset; no redistribution or commercial license granted by Lumen')
    (output / 'source.json').write_text(json.dumps(report, indent=2) + '\n')
    print(record['product'], count, 'triangles; dimensions', dimensions, flush=True)


if __name__ == '__main__':
    for record in json.loads((ROOT / 'assets/models/ikea-sources.json').read_text()):
        convert(record)
