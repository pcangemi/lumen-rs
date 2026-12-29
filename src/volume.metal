// Images for someone who walks: light from the probes of light_volume.rs, sun and mirrors
// from rays of their own. Appended to
// pathtrace.metal. Nothing here reaches the traced film.
struct Air {
    float4 origin, spacing;
    uint4 counts;
    float4 sun_direction, sun, average;
};
#define REACH 8
#define REACH_SIDE (REACH + 2)

// Light from around an axis: positive then negative for x, y and z.
float3 six_ways(device const float4 *faces, float3 n) {
    float3 part = n * n;
    return faces[n.x < 0 ? 1 : 0].xyz * part.x + faces[n.y < 0 ? 3 : 2].xyz * part.y +
           faces[n.z < 0 ? 5 : 4].xyz * part.z;
}
// Mean distance that a probe sees in a direction, and mean of its square.
float2 seen_from(device const float2 *reach, float3 d) {
    d /= abs(d.x) + abs(d.y) + abs(d.z);
    float2 p = d.xz;
    if (d.y < 0) p = (1 - abs(p.yx)) * select(float2(1), float2(-1), p < 0);
    float2 at = (p * .5f + .5f) * REACH + .5f, cell = floor(at), part = at - cell;
    uint i = uint(cell.y) * REACH_SIDE + uint(cell.x);
    return mix(mix(reach[i], reach[i + 1], part.x), mix(reach[i + REACH_SIDE], reach[i + REACH_SIDE + 1], part.x), part.y);
}
struct Around {
    float3 facing, behind, mirrored;
};
// Light that arrives at a point on the side of `n`, on the other side, and from `r`.
Around light_around(constant Air &air, device const uint *cells, device const float4 *light,
                    device const float2 *reach, float3 p, float3 n, float3 wo, float3 r) {
    // Start a little off the surface: what lies on it must not hide the probes in front.
    float3 from = p + (n * .5f + wo * .5f) * (.25f * air.spacing.w);
    float3 at = clamp((from - air.origin.xyz) / air.spacing.xyz, float3(0), float3(air.counts.xyz) - 1.001f);
    uint3 base = uint3(at);
    float3 part = at - float3(base);
    Around sum = {float3(0), float3(0), float3(0)}, open = sum;
    float total = 0, any = 0;
    for (uint corner = 0; corner < 8; corner++) {
        uint3 step = uint3(corner & 1, corner >> 1 & 1, corner >> 2), cell = base + step;
        uint probe = cells[cell.x + air.counts.x * (cell.y + air.counts.y * cell.z)];
        if (probe-- == 0) continue;
        float3 place = air.origin.xyz + float3(cell) * air.spacing.xyz, toward = place - from;
        float distance = max(length(toward), 1e-4f);
        toward /= distance;
        float3 share = mix(1 - part, part, float3(step));
        float weight = max(share.x * share.y * share.z, 1e-4f);
        device const float4 *faces = light + 6 * probe;
        Around one = {six_ways(faces, n), six_ways(faces, -n), six_ways(faces, r)};
        open.facing += one.facing * weight;
        open.behind += one.behind * weight;
        open.mirrored += one.mirrored * weight;
        any += weight;
        // Probes behind the surface, or that something hides, know little of its light.
        float ahead = dot(normalize(place - p), n) * .5f + .5f;
        weight *= ahead * ahead + .05f;
        float2 seen = seen_from(reach + REACH_SIDE * REACH_SIDE * probe, -toward);
        if (distance > seen.x) {
            float spread = max(seen.y - seen.x * seen.x, 2e-4f), past = distance - seen.x;
            float chance = spread / (spread + past * past);
            weight *= max(chance * chance * chance, 1e-3f);
        }
        sum.facing += one.facing * weight;
        sum.behind += one.behind * weight;
        sum.mirrored += one.mirrored * weight;
        total += weight;
    }
    if (any <= 0) return {air.average.xyz, air.average.xyz, air.average.xyz};
    if (total < 1e-5f) {
        sum = open;
        total = any;
    }
    return {sum.facing / total, sum.behind / total, sum.mirrored / total};
}

#define WALK_PARAMETERS                                                                                    \
    device const Primitive *primitives [[buffer(0)]], device const Node *nodes [[buffer(1)]],              \
        device const Material *materials [[buffer(2)]], device const Light *lights [[buffer(3)]],          \
        device float4 *film [[buffer(4)]], constant Params &params [[buffer(6)]],                          \
        device const uint *texels [[buffer(7)]], device const uint4 *textures [[buffer(8)]],               \
        device const IntersectionPrimitive *geometry [[buffer(9)]], constant Air &air [[buffer(13)]],      \
        device const uint *cells [[buffer(14)]], device const float4 *light [[buffer(15)]],                \
        device const float2 *reach [[buffer(16)]]
struct Walk {
    device const Primitive *primitives;
    device const Node *nodes;
    device const Material *materials;
    device const uint *texels;
    device const uint4 *textures;
    device const IntersectionPrimitive *geometry;
    device const uint *cells;
    device const float4 *light;
    device const float2 *reach;
};
#define WALK {primitives, nodes, materials, texels, textures, geometry, cells, light, reach}

// The surface as this ray meets it: its color, and the material and normal of that place.
float3 surface_at(Walk w, Hit h, float3 wo, thread Material &m, thread float3 &n) {
    m = w.materials[h.material];
    Hit shading = h;
    surface_shading(m, shading, wo, w.primitives, w.geometry, w.texels, w.textures);
    n = shading.n;
    return surface_color(m, h, w.texels, w.textures);
}
// Average the surface over a pixel this wide, in radians: fabrics would sparkle otherwise.
float3 surface_over(Walk w, Hit h, Ray ray, float width, thread Material &m, thread float3 &n) {
    float3 color = surface_at(w, h, -ray.d, m, n);
    Geometry g = geometry_at(w.primitives, w.geometry, h.primitive);
    if (width <= 0 || g.info.x != 1) return color;
    float3 e1 = g.p1.xyz, e2 = g.p2.xyz, across = cross(e1, e2);
    float size = dot(across, across), along = dot(ray.d, h.g);
    float3 t = tangent(ray.d), b = cross(ray.d, t);
    float2 surface = m.surface.xy;
    float count = 1;
    for (uint k = 0; k < 4; k++) {
        float2 shift = width * .35f * float2(k & 1 ? 1 : -1, k & 2 ? 1 : -1);
        float3 d = normalize(ray.d + t * (shift.x + .4f * shift.y) + b * (shift.y - .4f * shift.x));
        float slope = dot(d, h.g);
        if (slope * along <= 0 || size <= 0) continue;
        float distance = min(h.t * along / slope, 1.5f * h.t);
        float3 v = ray.o + d * distance - g.p0.xyz;
        SurfaceIntersection found = {distance, float2(dot(cross(v, e2), across), dot(cross(e1, v), across)) / size};
        Hit near = surface_hit(w.primitives[h.primitive], g, {ray.o, d}, h.primitive, found);
        Material other;
        float3 normal;
        color += surface_at(w, near, -d, other, normal);
        n += normal;
        surface += other.surface.xy;
        count++;
    }
    n = normalize(n);
    m.surface.xy = surface / count;
    return color / count;
}

// Light that comes along a ray. Probes leave out what they sample apart: lamps and the sun.
float3 look(Walk w, constant Params &params, constant Air &air, Ray ray, float width, bool probe) {
    float3 tint = 1, result = 0;
    for (uint depth = 0; depth < 10; depth++) {
        Hit h;
        if (!intersect(w.primitives, w.geometry, w.nodes, ray, INFINITY, false, h, w.materials, w.texels, w.textures)) {
            float3 sky = environment_radiance(ray.d, params, w.texels, w.textures);
            if (probe && air.sun.w > 0) sky *= min(1.0f, air.sun.w / max(lum(sky), 1e-12f));
            return result + tint * sky;
        }
        Material m = w.materials[h.material];
        float3 wo = -ray.d;
        if (m.surface.z > .5f) {
            // Panes and glassware: what shows through them, and a faint reflection.
            float through = thin_transmittance(clamp(dot(h.g, wo), 0.0f, 1.0f), m.surface.w);
            if (depth == 0 && !probe)
                result += tint * (1 - through) * (1 - m.finish.z) *
                          light_around(air, w.cells, w.light, w.reach, h.p, h.g, wo, reflect(ray.d, h.g)).mirrored;
            tint *= through;
            ray.o = offset(h.p, h.g, ray.d);
            continue;
        }
        if (max3(m.emission.xyz) > 0) return probe ? result : result + tint * m.emission.xyz;
        float3 n, color = surface_over(w, h, ray, depth == 0 ? width : 0, m, n), r = reflect(ray.d, n);
        if (m.surface.x < .15f && m.surface.y > .5f && depth < 3) {
            if (dot(r, h.g) <= 0) r = reflect(ray.d, h.g);
            tint *= color;
            ray = {offset(h.p, h.g, r), r};
            continue;
        }
        Around around = light_around(air, w.cells, w.light, w.reach, h.p, n, wo, r);
        float veil = m.absorption.w, metal = m.surface.y;
        float3 f0 = mix(float3(.04f), color, metal);
        float grazing = pow(1 - clamp(dot(n, wo), 0.0f, 1.0f), 5.0f);
        float3 shine = f0 + (max(float3(1 - m.surface.x), f0) - f0) * grazing;
        result += tint * ((1 - veil) * ((1 - metal) * color * (1 - shine) * around.facing + shine * around.mirrored) +
                          veil * color * around.behind);
        float3 s = air.sun_direction.xyz;
        if (air.sun_direction.w > 0 && dot(n, s) * dot(h.g, s) > 0 && (dot(h.g, s) > 0 || veil > 0)) {
            float pdf;
            float3 lit = eval(m, color, n, wo, s, pdf) * abs(dot(n, s));
            if (max3(lit) > 0) {
                Ray up = {offset(h.p, h.g, s), s};
                result += tint * lit * air.sun.xyz *
                          shadow_transmittance(w.primitives, w.geometry, w.nodes, up, INFINITY, w.materials, w.texels, w.textures);
            }
        }
        return result;
    }
    return result;
}

kernel void walk_preview(WALK_PARAMETERS, uint2 position [[thread_position_in_grid]]) {
    // params.tile: the band of rows of this command.
    uint x = position.x, y = position.y + params.tile.y;
    Camera c = params.camera;
    float sx = 2 * (float(x) + .5f) / float(params.image.x) - 1;
    float sy = 1 - 2 * (float(y) + .5f) / float(params.image.y);
    Ray ray = {c.origin.xyz, normalize(c.forward.xyz + sx * c.right.w * c.right.xyz + sy * c.up.w * c.up.xyz)};
    Walk w = WALK;
    film[y * params.image.x + x] = float4(look(w, params, air, ray, 2 * c.up.w / float(params.image.y), false), 1);
}

// Light that reaches a probe around one of its six directions, given what the probes knew
// before: every round adds a bounce.
kernel void gather_light(WALK_PARAMETERS, device const float4 *probes [[buffer(17)]], uint id [[thread_position_in_grid]]) {
    uint face = id % 6;
    float3 axis = 0, from = probes[id / 6].xyz, sum = 0;
    axis[face / 2] = face % 2 == 0 ? 1 : -1;
    Walk w = WALK;
    for (uint sample = params.image.z; sample < params.image.w; sample++) {
        Stratified draw = stratified(id, sample, params.config.y, 0, hash32(id ^ hash32(sample)) | 1u);
        float2 d = disk(draw);
        Ray ray = {from, to_world(float3(d, sqrt(max(0.0f, 1 - dot(d, d)))), axis)};
        float3 found = look(w, params, air, ray, 0, true);
        // Lamps are small: aim at them.
        if (params.config.z > 0) {
            begin_stage(draw, 1);
            float pick = random_float(draw);
            uint lo = 0, hi = params.config.z - 1;
            while (lo < hi) {
                uint mid = (lo + hi) / 2;
                if (lights[mid].cdf < pick) lo = mid + 1; else hi = mid;
            }
            Geometry g = geometry_at(primitives, geometry, lights[lo].primitive);
            begin_stage(draw, 2);
            float3 at, normal;
            if (g.info.x == 0) {
                normal = sphere_sample(draw);
                at = g.p0.xyz + normal * g.p0.w;
            } else {
                float u = sqrt(random_float(draw)), v = random_float(draw);
                at = g.p0.xyz + g.p1.xyz * (u * (1 - v)) + g.p2.xyz * (u * v);
                normal = normalize(cross(g.p1.xyz, g.p2.xyz));
            }
            at = offset(at, normal, from - at);
            float3 toward = at - from;
            float squared = dot(toward, toward), distance = sqrt(squared);
            toward /= distance;
            float cosine = dot(toward, axis) * abs(dot(toward, normal));
            if (dot(toward, axis) > 0 && cosine > 0) {
                float seen = shadow_transmittance(primitives, geometry, nodes, {from, toward}, distance - 1e-4f,
                                                  materials, texels, textures);
                // A lamp this close would stand out as a spot on the ceiling.
                found += materials[g.info.y].emission.xyz *
                         (seen * cosine * lights[lo].area / (PI * max(squared, .06f) * light_prob(lights, lo)));
            }
        }
        if (all(isfinite(found))) sum += found;
    }
    film[id] += float4(sum, float(params.image.w - params.image.z));
}
