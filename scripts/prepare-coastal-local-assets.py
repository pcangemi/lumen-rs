"""Download free authored assets and retain their full evaluated meshes locally.

Run with Blender --background --disable-autoexec --python-exit-code 1
--python scripts/prepare-coastal-local-assets.py. Royalty-free source files and
converted geometry stay in .runtime; they are not redistributed in Git.
"""
import hashlib
import importlib.util
import json
import urllib.request
import uuid
from pathlib import Path

import bpy
import bmesh

ROOT = Path(__file__).resolve().parents[1]
HEADERS = {'User-Agent': 'BlenderKit/3.15', 'Referer': 'https://www.blenderkit.com/'}


def request(url):
    return urllib.request.urlopen(urllib.request.Request(url, headers=HEADERS), timeout=120)


def restore(record):
    path = ROOT / '.runtime/source-assets' / record['name'] / 'source.blend'
    if not path.exists():
        # The public download endpoint requires a scene UUID, including for free assets.
        with request(record['download_api'] + '?scene_uuid=' + str(uuid.uuid4())) as response:
            download = json.load(response)['filePath']
        path.parent.mkdir(parents=True, exist_ok=True)
        temporary = path.with_suffix('.part')
        digest = hashlib.sha256()
        with request(download) as response, temporary.open('wb') as output:
            while chunk := response.read(1024 * 1024):
                digest.update(chunk)
                output.write(chunk)
        if digest.hexdigest() != record['sha256']:
            temporary.unlink()
            raise ValueError('Source checksum mismatch: ' + record['name'])
        temporary.rename(path)
    if hashlib.sha256(path.read_bytes()).hexdigest() != record['sha256']:
        raise ValueError('Cached source checksum mismatch: ' + record['name'])
    return path


def bake_materials(objects, materials, output, resolution):
    """Evaluate source color/roughness graphs and tangent normals without lighting.

    Each source material gets its own texture set, so coincident UV islands in
    different materials do not overwrite one another. No irradiance is baked.
    """
    scene = bpy.context.scene
    scene.render.engine = 'CYCLES'
    scene.cycles.device = 'CPU'
    scene.cycles.samples = 1
    scene.render.threads_mode = 'FIXED'
    scene.render.threads = 10
    bpy.ops.object.select_all(action='DESELECT')
    for obj in objects:
        obj.hide_set(False)
        obj.select_set(True)
    bpy.context.view_layer.objects.active = objects[0]
    for channel, socket in [('color', 'Base Color'), ('roughness', 'Roughness'), ('normal', None)]:
        records = []
        for i, material in enumerate(materials):
            nodes = material.node_tree.nodes
            links = material.node_tree.links
            shader = next(node for node in nodes if node.type == 'BSDF_PRINCIPLED')
            target = next(node for node in nodes if node.type == 'OUTPUT_MATERIAL' and node.is_active_output)
            original = target.inputs['Surface'].links[0].from_socket
            image = bpy.data.images.new(f'{i}-{channel}', width=resolution, height=resolution, float_buffer=True)
            image.colorspace_settings.name = 'sRGB' if channel == 'color' else 'Non-Color'
            image.filepath_raw = str(output / f'{i}-{channel}.png')
            image.file_format = 'PNG'
            texture = nodes.new('ShaderNodeTexImage')
            texture.image = image
            nodes.active = texture
            emission = None
            if socket:
                emission = nodes.new('ShaderNodeEmission')
                input_socket = shader.inputs[socket]
                if input_socket.is_linked:
                    links.new(input_socket.links[0].from_socket, emission.inputs['Color'])
                else:
                    value = input_socket.default_value
                    emission.inputs['Color'].default_value = (value, value, value, 1) if isinstance(value, float) else value
                links.new(emission.outputs[0], target.inputs['Surface'])
            records.append((material, target, original, texture, emission, image))
        bpy.ops.object.bake(type='NORMAL' if socket is None else 'EMIT', use_clear=True, margin=8,
                            normal_space='TANGENT')
        for material, target, original, texture, emission, image in records:
            image.save()
            if emission:
                material.node_tree.links.new(original, target.inputs['Surface'])
                material.node_tree.nodes.remove(emission)
            material.node_tree.nodes.remove(texture)
            bpy.data.images.remove(image)


def convert(record):
    source = restore(record)
    bpy.ops.wm.open_mainfile(filepath=str(source), use_scripts=False)
    names = record['objects']
    objects = ([bpy.data.objects[name] for name in names] if names else
               [obj for obj in bpy.context.scene.objects if obj.type == 'MESH' and not obj.hide_render])
    if bounds := record.get('selection_bounds'):
        # Extract complete source joinery inside the chosen architectural bay.
        # This is a component selection, not mesh simplification.
        kept = []
        for obj in objects:
            mesh = bmesh.new()
            mesh.from_mesh(obj.data)
            outside = [v for v in mesh.verts if any(
                not bounds[0][k] <= (obj.matrix_world @ v.co)[k] <= bounds[1][k] for k in range(3))]
            bmesh.ops.delete(mesh, geom=outside, context='VERTS')
            mesh.to_mesh(obj.data)
            mesh.free()
            if obj.data.polygons:
                kept.append(obj)
        objects = kept
        bpy.context.view_layer.update()
    if record['name'] == 'coastal_pine':
        # The source uses 3D procedural coordinates, but carries unused NaN UVs.
        # Remove only that unused layer; geometry and normals remain unchanged.
        for obj in objects:
            for layer in list(obj.data.uv_layers):
                obj.data.uv_layers.remove(layer)
    materials = list(dict.fromkeys(slot.material for obj in objects for slot in obj.material_slots if slot.material))
    slots = {mat.name: i for i, mat in enumerate(materials)}
    output = ROOT / '.runtime/assets' / record['name']
    output.mkdir(parents=True, exist_ok=True)
    if resolution := record.get('bake_resolution'):
        bake_materials(objects, materials, output, resolution)
    lines = []
    for i, material in enumerate(materials):
        shader = next((node for node in material.node_tree.nodes if node.type == 'BSDF_PRINCIPLED'), None)
        color = list(shader.inputs['Base Color'].default_value[:3]) if shader else [.5, .5, .5]
        roughness = float(shader.inputs['Roughness'].default_value) if shader else .6
        metal = float(shader.inputs['Metallic'].default_value) if shader else 0
        # Building finishes and tree shading are explicitly adapted by the scene.
        # The source node graphs are not silently claimed to be equivalent MTLs.
        lines += [f'newmtl material_{i}', 'Kd ' + ' '.join(map(str, color)), f'Pr {roughness}', f'Pm {metal}']
        if record.get('bake_resolution'):
            lines += ['Kd 1 1 1', 'Pr 1', f'map_Kd {i}-color.png',
                      f'map_Pr {i}-roughness.png', f'norm {i}-normal.png']
        if 'glass' in material.name.lower():
            lines += ['d 0', 'Ni 1.52']
        lines.append('')
    (output / (record['name'] + '.mtl')).write_text('\n'.join(lines))
    (output / 'materials.json').write_text(json.dumps([mat.name for mat in materials], indent=2) + '\n')
    spec = importlib.util.spec_from_file_location('coastal_export', ROOT / 'scripts/prepare-coastal-assets.py')
    exporter = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(exporter)
    exporter.export(objects, {'materials': [{'name': mat.name} for mat in materials]}, slots,
                    output, record['name'], record['name'], use_uv=record['name'] != 'coastal_pine')
    (output / 'source.json').write_text(json.dumps(record, indent=2) + '\n')


if __name__ == '__main__':
    for record in json.loads((ROOT / 'assets/models/coastal-local-sources.json').read_text()):
        convert(record)
