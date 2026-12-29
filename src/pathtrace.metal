#include <metal_stdlib>
#ifndef LUMEN_WAVEFRONT
#define LUMEN_WAVEFRONT 0
#endif
#if LUMEN_NATIVE_TRAVERSAL
#include <metal_raytracing>
#endif
using namespace metal;
#ifndef LUMEN_WIDE_BVH
#define LUMEN_WIDE_BVH 0
#endif
#ifndef LUMEN_BVH_STACK_SIZE
#define LUMEN_BVH_STACK_SIZE 64
#endif
constant bool compact_geometry_feature [[function_constant(2)]];
constant bool compact_geometry = is_function_constant_defined(compact_geometry_feature) ? compact_geometry_feature : false;
constant bool volume_feature [[function_constant(0)]];
constant bool opacity_feature [[function_constant(1)]];
constant bool has_volumes = is_function_constant_defined(volume_feature) ? volume_feature : true;
constant bool has_opacity = is_function_constant_defined(opacity_feature) ? opacity_feature : true;

#if LUMEN_WAVEFRONT
#define CONNECT_PARAMETER , thread ShadowRequest &request, device const uint *grid, thread uint &light_row
#define CONNECT_ARGUMENT , request, grid, light_row
#else
#define CONNECT_PARAMETER NATIVE_PARAMETER
#define CONNECT_ARGUMENT NATIVE_ARGUMENT
#endif
#if LUMEN_NATIVE_TRAVERSAL
using namespace metal::raytracing;
struct NativeContext {
    primitive_acceleration_structure acceleration;
    intersection_function_table<> functions;
};
#define NATIVE_PARAMETER , NativeContext native
#define NATIVE_ARGUMENT , native
#define NATIVE_BINDINGS primitive_acceleration_structure acceleration [[buffer(10)]], intersection_function_table<> functions [[buffer(11)]],
#define NATIVE_CONTEXT NativeContext native = {acceleration, functions};
#else
#define NATIVE_PARAMETER
#define NATIVE_ARGUMENT
#define NATIVE_BINDINGS
#define NATIVE_CONTEXT
#endif

struct Primitive {
#if !LUMEN_SPLIT_GEOMETRY
    float4 p0, p1, p2;
#endif
    float4 n0, n1, n2;
#if LUMEN_DENSE_ATTRIBUTES
    float4 uv;
#else
    float4 uv01, uv2;
#endif
#if !LUMEN_SPLIT_GEOMETRY
    uint4 info;
#endif
};
// Geometry is the logical record; IntersectionPrimitive is its storage layout.
struct Geometry {
    float4 p0, p1, p2;
    uint4 info;
};
struct IntersectionPrimitive {
    float4 p0, p1, p2;
#if !LUMEN_DENSE_GEOMETRY
    uint4 info;
#endif
};
Geometry unpack_geometry(device const IntersectionPrimitive &g) {
#if LUMEN_DENSE_GEOMETRY
    uint encoded = as_type<uint>(g.p1.w);
    return {g.p0, g.p1, g.p2, uint4(encoded & 1, encoded >> 1, as_type<uint>(g.p2.w), 0)};
#else
    return {g.p0, g.p1, g.p2, g.info};
#endif
}
float2 vertex_uv0(device const Primitive &p) {
#if LUMEN_DENSE_ATTRIBUTES
    return float2(p.n0.w, p.n1.w);
#else
    return p.uv01.xy;
#endif
}
float2 vertex_uv1(device const Primitive &p) {
#if LUMEN_DENSE_ATTRIBUTES
    return float2(p.n2.w, p.uv.x);
#else
    return p.uv01.zw;
#endif
}
float2 vertex_uv2(device const Primitive &p) {
#if LUMEN_DENSE_ATTRIBUTES
    return p.uv.yz;
#else
    return p.uv2.xy;
#endif
}
#ifndef LUMEN_BVH4
#define LUMEN_BVH4 0
#endif
#if LUMEN_BVH4
struct Node {
    float4 bounds[6]; // lower and upper planes of four children, per axis
    uint4 children;
};
#elif LUMEN_WIDE_BVH
struct Node {
    float4 lower_x, lower_y, lower_z, upper_x, upper_y, upper_z;
    uint4 first, count, axes;
};
#else
struct Node {
    float4 lo, hi;
#if !LUMEN_COMPACT_NODES
    uint4 data;
#endif
};
uint4 node_data(device const Node &node) {
#if LUMEN_COMPACT_NODES
    uint first = as_type<uint>(node.lo.w), encoded = as_type<uint>(node.hi.w);
    uint tag = encoded >> 30, value = encoded & 0x3fffffff;
    return tag == 3 ? uint4(first, value, 0, 0) : uint4(first, 0, value, tag);
#else
    return node.data;
#endif
}
#endif
Geometry geometry_at(device const Primitive *p,
                                  device const IntersectionPrimitive *geometry, uint i) {
#if LUMEN_SPLIT_GEOMETRY
    return unpack_geometry(geometry[i]);
#else
    if (compact_geometry) return unpack_geometry(geometry[i]);
    return {p[i].p0, p[i].p1, p[i].p2, p[i].info};
#endif
}
struct Material {
    float4 base, emission, surface, absorption, detail;
    uint4 maps;
    float4 grain, finish;
};
struct Light {
    uint primitive, pad;
    float area, cdf;
};
struct Camera {
    float4 origin, forward, right, up;
};
struct Medium {
    float4 lo, hi, scattering, parameters;
};
struct Params {
    Camera camera;
    float4 sky, horizon, environment, environment_orientation;
    uint4 image, config;
    float4 adaptive;
    uint4 tile;
    Medium medium;
};
struct Ray {
    float3 o, d;
};
struct Hit {
    float t;
    float3 p, n, g;
    float2 uv;
    uint primitive, material;
    bool front;
};
struct SurfaceIntersection {
    float t;
    float2 barycentric;
};
constant float PI = 3.14159265358979323846f;
uint hash32(uint x) {
    x ^= x >> 16;
    x *= 0x7feb352du;
    x ^= x >> 15;
    x *= 0x846ca68bu;
    return x ^ (x >> 16);
}
float random_float(thread uint &r) {
    r ^= r << 13;
    r ^= r >> 17;
    r ^= r << 5;
    return float(r >> 8) * (1.0f / 16777216.0f);
}
// Owen-scrambled Sobol pairs. Each (pixel, vertex, stage) has its own shuffled sequence,
// so successive samples of a pixel fill every sampling square evenly.
struct Stratified {
    uint seed, index, stage;
    uint fallback; // Independent draws once a stage used its pair.
    float held;
    uint drawn;
};
uint owen_hash(uint x, uint seed) {
    // Laine-Karras style hash: every bit depends only on lower bits.
    x ^= x * 0x3d20adeau;
    x += seed;
    x *= (seed >> 16) | 1u;
    x ^= x * 0x05526c56u;
    x ^= x * 0x53a22864u;
    return x;
}
uint sobol_second(uint i) {
    // Pascal matrix modulo two: the second Sobol dimension before bit reversal.
    i ^= (i >> 1) & 0x55555555u;
    i ^= (i >> 2) & 0x33333333u;
    i ^= (i >> 4) & 0x0f0f0f0fu;
    i ^= (i >> 8) & 0x00ff00ffu;
    return i ^ (i >> 16);
}
Stratified stratified(uint pixel, uint sample, uint seed, uint vertex_index, uint fallback) {
    return {hash32(pixel ^ hash32(seed * 747796405u + 0x68bc21ebu)) + vertex_index * 0x9e3779b9u, sample, 0, fallback, 0, 0};
}
void begin_stage(thread uint &, uint) {}
void begin_stage(thread Stratified &s, uint stage) {
    s.stage = stage;
    s.drawn = 0;
}
float random_float(thread Stratified &s) {
    if (s.drawn++ == 0) {
        uint seed = hash32(s.seed + s.stage * 0x632be5abu);
        uint i = reverse_bits(owen_hash(reverse_bits(s.index), seed));
        uint x = reverse_bits(owen_hash(i, hash32(seed ^ 0xe95e1dd1u)));
        uint y = reverse_bits(owen_hash(sobol_second(i), hash32(seed ^ 0x3c6ef372u)));
        s.held = float(y >> 8) * (1.0f / 16777216.0f);
        return float(x >> 8) * (1.0f / 16777216.0f);
    }
    return s.drawn == 2 ? s.held : random_float(s.fallback);
}
template <typename R> float2 disk(thread R &r) {
    float radius = sqrt(random_float(r));
    float angle = 2 * PI * random_float(r);
    return radius * float2(cos(angle), sin(angle));
}
template <typename R> float3 sphere_sample(thread R &r) {
    float z = 1 - 2 * random_float(r);
    float a = 2 * PI * random_float(r);
    float v = sqrt(max(0.0f, 1 - z * z));
    return float3(v * cos(a), z, v * sin(a));
}
float max3(float3 v) { return max(v.x, max(v.y, v.z)); }
float lum(float3 v) { return dot(v, float3(.2126f, .7152f, .0722f)); }
float power(float a, float b) {
    a *= a;
    return a / max(a + b * b, 1e-30f);
}
float3 offset(float3 p, float3 n, float3 d) {
    return p + n * (dot(n, d) >= 0 ? 1.0f : -1.0f) * 2e-5f * max(1.0f, max3(abs(p)));
}
float3 tangent(float3 n) {
    return normalize(cross(abs(n.z) < .999f ? float3(0, 0, 1) : float3(1, 0, 0), n));
}
float3 to_world(float3 v, float3 n) {
    float3 t = tangent(n);
    return t * v.x + cross(n, t) * v.y + n * v.z;
}
bool box_hit(float3 lo, float3 hi, Ray r, float limit) {
    float a = 0, b = limit;
    for (uint k = 0; k < 3; k++) {
        if (abs(r.d[k]) < 1e-20f) {
            if (r.o[k] < lo[k] || r.o[k] > hi[k])
                return false;
            continue;
        }
        float t0 = (lo[k] - r.o[k]) / r.d[k], t1 = (hi[k] - r.o[k]) / r.d[k];
        a = max(a, min(t0, t1));
        b = min(b, max(t0, t1));
        if (b < a)
            return false;
    }
    return true;
}
// Cache the reciprocal per ray. Expand slab intervals conservatively to absorb
// reciprocal rounding; exact primitive tests still decide every surface hit.
bool box_hit_cached(float3 lo, float3 hi, float3 origin, float3 inverse,
                    bool3 parallel, float limit) {
    if (any(parallel & ((origin < lo) | (origin > hi)))) return false;
    float3 a = (lo - origin) * inverse, b = (hi - origin) * inverse;
    float3 near_t = select(min(a, b), float3(-INFINITY), parallel);
    float3 far_t = select(max(a, b), float3(INFINITY), parallel);
    near_t -= abs(near_t) * 1e-6f;
    far_t += abs(far_t) * 1e-6f;
    return min(limit, min(far_t.x, min(far_t.y, far_t.z))) >= max(0.0f, max3(near_t));
}
// Visibility needs distance only for opaque surfaces. Keep normals and UVs out of
// that path, particularly the transcendental functions used for sphere UVs.
template<typename PrimitiveData>
bool primitive_intersection(device const PrimitiveData &p, Ray ray, float limit,
                            thread SurfaceIntersection &intersection) {
    float t;
#if LUMEN_DENSE_GEOMETRY
    uint kind = as_type<uint>(p.p1.w) & 1;
#else
    uint kind = p.info.x;
#endif
    if (kind == 0) {
        float3 oc = ray.o - p.p0.xyz;
        float b = dot(oc, ray.d);
        float3 perpendicular = oc - ray.d * b;
        float disc = p.p0.w * p.p0.w - dot(perpendicular, perpendicular);
        if (disc < 0)
            return false;
        float d = sqrt(disc);
        t = -b - d;
        if (t <= 1e-5f)
            t = -b + d;
        if (t <= 1e-5f || t >= limit)
            return false;
        intersection.barycentric = 0;
    } else {
        float3 e1 = p.p1.xyz, e2 = p.p2.xyz, q = cross(ray.d, e2);
        float det = dot(e1, q);
        float3 determinant_terms = abs(e1 * q);
        float determinant_scale = determinant_terms.x + determinant_terms.y + determinant_terms.z;
        if (abs(det) <= 1e-7f * determinant_scale)
            return false;
        float inv = 1 / det;
        float3 s = ray.o - p.p0.xyz;
        float u = dot(s, q) * inv;
        if (u < 0 || u > 1)
            return false;
        q = cross(s, e1);
        float w = dot(ray.d, q) * inv;
        if (w < 0 || u + w > 1)
            return false;
        t = dot(e2, q) * inv;
        if (t <= 1e-5f || t >= limit)
            return false;
        intersection.barycentric = float2(u, w);
    }
    intersection.t = t;
    return true;
}
Hit surface_hit(device const Primitive &p, Geometry g, Ray ray, uint index,
                SurfaceIntersection intersection) {
    Hit hit;
    float t = intersection.t;
    float3 outward, shading;
    if (g.info.x == 0) {
        float3 oc = ray.o - g.p0.xyz;
        outward = normalize(oc + ray.d * t);
        shading = outward;
        hit.uv = float2(.5f + atan2(outward.z, outward.x) / (2 * PI), .5f - asin(outward.y) / PI);
    } else {
        float u = intersection.barycentric.x, w = intersection.barycentric.y;
        hit.uv = vertex_uv0(p) * (1 - u - w) + vertex_uv1(p) * u + vertex_uv2(p) * w;
        outward = normalize(cross(g.p1.xyz, g.p2.xyz));
        shading = p.n0.xyz * (1 - u - w) + p.n1.xyz * u + p.n2.xyz * w;
        shading = dot(shading, shading) > 1e-12f ? normalize(shading) : outward;
    }
    if (dot(shading, outward) < 0)
        shading = -shading;
    hit.front = dot(ray.d, outward) < 0;
    hit.g = hit.front ? outward : -outward;
    hit.n = hit.front ? shading : -shading;
    if (dot(hit.n, -ray.d) <= 0)
        hit.n = hit.g;
    hit.t = t;
    hit.p = ray.o + t * ray.d;
    hit.primitive = index;
    hit.material = g.info.y;
    return hit;
}
// The curved surface that a facet stands for; see `Primitive::curved`.
void curved_surface(device const Primitive &p, Geometry g, Hit hit, thread float3 &from, thread float3 &side) {
    if (g.info.x != 1) return;
    float3 e1 = g.p1.xyz, e2 = g.p2.xyz, v = hit.p - g.p0.xyz;
    float a = dot(e1, e1), b = dot(e1, e2), c = dot(e2, e2), determinant = a * c - b * b;
    if (determinant <= 0) return;
    float d = dot(v, e1), e = dot(v, e2);
    float u = clamp((c * d - b * e) / determinant, 0.0f, 1.0f);
    float w = clamp((a * e - b * d) / determinant, 0.0f, 1.0f - u);
    float3 normal = p.n0.xyz * (1 - u - w) + p.n1.xyz * u + p.n2.xyz * w;
    float facing = dot(normal, hit.g) < 0 ? -1.0f : 1.0f;
    float3 n0 = p.n0.xyz * facing, n1 = p.n1.xyz * facing, n2 = p.n2.xyz * facing;
    float spread = max3(float3(length_squared(n0 - hit.g), length_squared(n1 - hit.g), length_squared(n2 - hit.g)));
    constexpr float limit = .03f;
    if (spread < 1e-8f || spread >= .5f || spread * max(a, c) > limit * limit) return;
    float3 lift = -(n0 * (min(dot(v, n0), 0.0f) * (1 - u - w)) + n1 * (min(dot(v - e1, n1), 0.0f) * u) +
                    n2 * (min(dot(v - e2, n2), 0.0f) * w));
    if (all(lift == 0)) return;
    from = hit.p + lift;
    side = normalize(normal * facing);
}
// How the surface leans near its rounded edges, and the height that clears its own plane; see
// `edges::lean`. Zero away from them.
void round_edge(float turn, float across, float distance, float height, float radius, float3 inward, thread float4 &lean) {
    radius = min(radius, .5f * height);
    if (turn <= 0 || distance >= radius) return;
    float slope = tan(turn * .5f * (1 - max(distance, 0.0f) / radius));
    lean.xyz += inward * (across * slope);
    lean.w = max(lean.w, max(distance, 0.0f) * slope);
}
float4 edge_lean(device const Primitive &p, Geometry g, Hit hit, float radius) {
    float4 lean = 0;
#if !LUMEN_DENSE_ATTRIBUTES
    uint3 lanes = uint3(p.n0.w, p.n1.w, p.n2.w);
    if (g.info.x != 1 || radius <= 0 || all(lanes == 0)) return lean;
    float3 e1 = g.p1.xyz, e2 = g.p2.xyz, normal = cross(e1, e2), from = hit.p - g.p0.xyz;
    float size = length(normal), u = dot(cross(from, e2), normal) / (size * size),
          w = dot(cross(e1, from), normal) / (size * size);
    float shares[3] = {1 - u - w, u, w};
    float3 sides[3] = {e2 - e1, -e2, e1};
    float front = hit.front ? PI / 127 : -PI / 127;
    for (uint k = 0; k < 3; k++) {
        uint lane = lanes[k];
        if (lane == 0) continue;
        bool diagonal = lane >= 65536;
        for (uint step = diagonal ? 1 : 0; step < (diagonal ? 3u : 1u); step++) {
            uint j = (k + step) % 3, turn = step == 2 ? (lane >> 8) & 255 : lane & 255;
            float along = length(sides[j]), height = size / along;
            float share = diagonal ? 1 - shares[j] : shares[j];
            round_edge(float(int(turn) - 128) * front, diagonal ? 1 : -1, share * height, height, radius,
                       cross(normal, sides[j]) / (size * along), lean);
        }
    }
#endif
    return lean;
}
float3 turned_normal(float3 n, float3 tilt, float3 outgoing) {
    float3 turned = normalize(n + tilt);
    float facing = dot(turned, outgoing);
    return facing < .05f ? normalize(turned + outgoing * (.05f - facing)) : turned;
}
float3 texture_sample(device const uint *texels, device const uint4 *textures, uint index,
                      float2 uv);
float2 surface_uv(Material material, Hit hit);
float fresnel(float c, float ei, float et);
float thin_transmittance(float cosine, float ior) {
    float r = fresnel(clamp(abs(cosine), 0.0f, 1.0f), 1.0f, ior);
    return (1 - r) / (1 + r);
}

#if LUMEN_NATIVE_TRAVERSAL
struct NativePayload {
    device const Primitive *attributes;
    device const IntersectionPrimitive *geometry;
    device const Material *materials;
    device const uint *texels;
    device const uint4 *textures;
};
struct NativeIntersection {
    bool accept [[accept_intersection]];
    float distance [[distance]];
};
// Native traversal changes only candidate selection. Keep the same robust sphere
// and triangle equations, opacity threshold, normals and texture coordinates.
[[intersection(bounding_box)]]
NativeIntersection native_intersection(float3 origin [[origin]], float3 direction [[direction]],
    uint index [[primitive_id]], float limit [[max_distance]], ray_data NativePayload &payload [[payload]]) {
    Ray ray = {origin, direction};
    SurfaceIntersection intersection;
    if (!primitive_intersection(payload.geometry[index], ray, limit, intersection)) return {false, 0};
    Material material = payload.materials[unpack_geometry(payload.geometry[index]).info.y];
    if (has_opacity && material.maps.w > 0) {
        Hit hit = surface_hit(payload.attributes[index], unpack_geometry(payload.geometry[index]), ray, index, intersection);
        if (texture_sample(payload.texels, payload.textures, material.maps.w - 1, surface_uv(material, hit)).x < .5f)
            return {false, 0};
    }
    return {true, intersection.t};
}
bool intersect_native(NativeContext native, device const Primitive *p,
    device const IntersectionPrimitive *geometry, Ray ray, float limit, thread Hit &hit,
    device const Material *materials, device const uint *texels, device const uint4 *textures) {
    NativePayload payload = {p, geometry, materials, texels, textures};
    intersector<> query;
    query.accept_any_intersection(false);
    auto result = query.intersect(metal::raytracing::ray(ray.o, ray.d, 0, limit),
                                  native.acceleration, native.functions, payload);
    if (result.type == intersection_type::none) return false;
    SurfaceIntersection intersection;
    // Reconstruct using the original limit, so strict closest-hit comparisons
    // do not reject the distance already accepted by the intersection function.
    if (!primitive_intersection(geometry[result.primitive_id], ray, limit, intersection)) return false;
    hit = surface_hit(p[result.primitive_id], unpack_geometry(geometry[result.primitive_id]), ray, result.primitive_id, intersection);
    return true;
}
#endif


#if LUMEN_BVH4
// Near-first four-way traversal. Child planes are chosen by direction sign, so empty
// lanes (inverted bounds) always miss; pending children are culled again when popped.
bool intersect_bvh4(device const Primitive *p, device const IntersectionPrimitive *geometry, device const Node *nodes, Ray ray, float limit,
               bool any_hit, device const Material *materials,
               device const uint *texels, device const uint4 *textures,
               bool transmit_sheets, thread float &visibility,
               thread uint &closest_primitive, thread SurfaceIntersection &closest_intersection) {
    uint pending[LUMEN_BVH_STACK_SIZE];
    float entry[LUMEN_BVH_STACK_SIZE];
    uint sp = 0, current = 0;
    closest_primitive = 0xffffffffu;
    float3 d = select(ray.d, copysign(float3(1e-20f), ray.d), abs(ray.d) < float3(1e-20f));
    float3 inverse = 1.0f / d;
    uint3 side = uint3(d < 0);
    while (true) {
        if (current < 0x80000000u) {
            device const Node &node = nodes[current];
            float4 nx = (node.bounds[side.x] - ray.o.x) * inverse.x, fx = (node.bounds[1 - side.x] - ray.o.x) * inverse.x;
            float4 ny = (node.bounds[2 + side.y] - ray.o.y) * inverse.y, fy = (node.bounds[3 - side.y] - ray.o.y) * inverse.y;
            float4 nz = (node.bounds[4 + side.z] - ray.o.z) * inverse.z, fz = (node.bounds[5 - side.z] - ray.o.z) * inverse.z;
            float4 near_t = max(max(nx, ny), max(nz, 0.0f));
            float4 far_t = min(min(fx, fy), fz) * 1.000002f;
            uint4 child = node.children;
            // Missed lanes sort last and are never pushed.
            near_t = select(float4(INFINITY), near_t, near_t <= min(far_t, limit));
#define ORDER(a, b) if (near_t[b] < near_t[a]) { float t = near_t[a]; near_t[a] = near_t[b]; near_t[b] = t; uint c = child[a]; child[a] = child[b]; child[b] = c; }
            ORDER(0, 1) ORDER(2, 3) ORDER(0, 2) ORDER(1, 3) ORDER(1, 2)
#undef ORDER
            if (near_t.w < INFINITY) { pending[sp] = child.w; entry[sp++] = near_t.w; }
            if (near_t.z < INFINITY) { pending[sp] = child.z; entry[sp++] = near_t.z; }
            if (near_t.y < INFINITY) { pending[sp] = child.y; entry[sp++] = near_t.y; }
            if (near_t.x < INFINITY) { current = child.x; continue; }
        } else {
            uint first = current & 0x3ffffffu, end = first + ((current >> 26) & 31);
            for (uint i = first; i < end; i++) {
                SurfaceIntersection intersection;
                if (!primitive_intersection(geometry[i], ray, limit, intersection)) continue;
                if (has_opacity || transmit_sheets) {
                    device const Material &material = materials[unpack_geometry(geometry[i]).info.y];
                    bool cutout = has_opacity && material.maps.w > 0, sheet = transmit_sheets && material.surface.z == 2;
                    if (cutout || sheet) {
                        Hit candidate = surface_hit(p[i], unpack_geometry(geometry[i]), ray, i, intersection);
                        if (cutout && texture_sample(texels, textures, material.maps.w - 1, surface_uv(material, candidate)).x < .5f)
                            continue;
                        if (sheet) {
                            visibility *= thin_transmittance(dot(candidate.g, ray.d), material.surface.w);
                            continue;
                        }
                    }
                }
                if (any_hit) return true;
                limit = intersection.t;
                closest_primitive = i;
                closest_intersection = intersection;
            }
        }
        do {
            if (sp == 0) return closest_primitive != 0xffffffffu;
            current = pending[--sp];
        } while (entry[sp] >= limit);
    }
}
#else
bool intersect_impl(device const Primitive *p, device const IntersectionPrimitive *geometry, device const Node *nodes, Ray ray, float limit,
               bool any_hit, device const Material *materials,
               device const uint *texels, device const uint4 *textures,
               bool transmit_sheets, thread float &visibility,
               thread uint &closest_primitive, thread SurfaceIntersection &closest_intersection) {
    uint stack[LUMEN_BVH_STACK_SIZE];
    uint sp = 1;
    stack[0] = LUMEN_WIDE_BVH ? 0xffffffffu : 0;
    bool found = false;
    closest_primitive = 0xffffffffu;
#if LUMEN_CACHED_BOUNDS || LUMEN_WIDE_BVH
    bool3 parallel = abs(ray.d) < float3(1e-20f);
    float3 inverse = 1.0f / select(ray.d, float3(1), parallel);
#endif
    while (sp > 0) {
#if LUMEN_WIDE_BVH
        uint entry = stack[--sp], address = 0;
        uint4 data = 0;
        if (entry != 0xffffffffu) {
            device const Node &parent = nodes[entry >> 2];
            uint lane = entry & 3;
            data = uint4(parent.first[lane], parent.count[lane], 0, 0);
            address = data.x;
        }
        if (data.y == 0) {
            device const Node &node = nodes[address];
            float4 near_t = 0, far_t = limit;
            bool4 active = node.count != uint4(0xffffffffu);
            for (uint axis = 0; axis < 3; axis++) {
                float4 lo = axis == 0 ? node.lower_x : (axis == 1 ? node.lower_y : node.lower_z);
                float4 hi = axis == 0 ? node.upper_x : (axis == 1 ? node.upper_y : node.upper_z);
                if (parallel[axis]) {
                    active &= (ray.o[axis] >= lo) & (ray.o[axis] <= hi);
                } else {
                    float4 a = (lo - ray.o[axis]) * inverse[axis], b = (hi - ray.o[axis]) * inverse[axis];
                    float4 n = min(a, b), f = max(a, b);
                    near_t = max(near_t, n - abs(n) * 1e-6f);
                    far_t = min(far_t, f + abs(f) * 1e-6f);
                }
            }
            active &= far_t >= near_t;
            // Preserve the original binary visit order, including coincident surfaces.
            uint far_branch = ray.d[node.axes.x] >= 0 ? 1 : 0;
            for (uint visit = 0; visit < 2; visit++) {
                uint branch = far_branch ^ visit;
                uint far_child = ray.d[node.axes[branch + 1]] >= 0 ? 1 : 0;
                for (uint child = 0; child < 2; child++) {
                    uint lane = branch * 2 + (far_child ^ child);
                    if (active[lane]) stack[sp++] = address * 4 + lane;
                }
            }
            continue;
        }
#else
        device const Node &node = nodes[stack[--sp]];
#if LUMEN_CACHED_BOUNDS
        if (!box_hit_cached(node.lo.xyz, node.hi.xyz, ray.o, inverse, parallel, limit)) continue;
#else
        if (!box_hit(node.lo.xyz, node.hi.xyz, ray, limit)) continue;
#endif
        uint4 data = node_data(node);
#endif
        if (data.y > 0) {
            for (uint i = data.x; i < data.x + data.y; i++) {
                SurfaceIntersection intersection;
#if LUMEN_SPLIT_GEOMETRY
                bool found_intersection = primitive_intersection(geometry[i], ray, limit, intersection);
#else
                bool found_intersection = compact_geometry
                    ? primitive_intersection(geometry[i], ray, limit, intersection)
                    : primitive_intersection(p[i], ray, limit, intersection);
#endif
                if (found_intersection) {
#if LUMEN_VISIBILITY_FLAGS
                    // Immutable classification removes material-buffer reads for
                    // ordinary blockers. Cutouts and thin sheets retain full evaluation.
                    uint flags = geometry[i].info.w;
                    bool needs_material = (has_opacity && (flags & 1) != 0) ||
                                          (transmit_sheets && (flags & 2) != 0);
                    if (any_hit && !needs_material) return true;
                    if (needs_material) {
#endif
                    uint material_index = geometry_at(p, geometry, i).info.y;
                    Material material = materials[material_index];
                    if (any_hit && (!has_opacity || material.maps.w == 0) &&
                        (!transmit_sheets || material.surface.z != 2))
                        return true;
                    if ((has_opacity && material.maps.w > 0) || (transmit_sheets && material.surface.z == 2)) {
                        Hit candidate = surface_hit(p[i], geometry_at(p, geometry, i), ray, i, intersection);
                        if ((has_opacity && material.maps.w > 0) && texture_sample(texels, textures, material.maps.w - 1,
                                                                  surface_uv(material, candidate))
                                                           .x < .5f)
                            continue;
                        if (transmit_sheets && material.surface.z == 2) {
                            visibility *= thin_transmittance(dot(candidate.g, ray.d), material.surface.w);
                            continue;
                        }
                    }
#if LUMEN_VISIBILITY_FLAGS
                    }
#endif
                    if (any_hit)
                        return true;
                    found = true;
                    limit = intersection.t;
                    closest_primitive = i;
                    closest_intersection = intersection;
                }
            }
        }
#if !LUMEN_WIDE_BVH
        else {
            bool positive = ray.d[data.w] >= 0;
            stack[sp++] = positive ? data.z : data.x;
            stack[sp++] = positive ? data.x : data.z;
        }
#endif
    }
    return found;
}
#endif
// Nearest accepted primitive, without shading attributes.
bool closest_hit(device const Primitive *p, device const IntersectionPrimitive *geometry, device const Node *nodes, Ray ray, float limit,
                 bool any_hit, device const Material *materials, device const uint *texels, device const uint4 *textures,
                 bool transmit_sheets, thread float &visibility, thread uint &index, thread SurfaceIntersection &found NATIVE_PARAMETER) {
#if   LUMEN_BVH4
    return intersect_bvh4(p, geometry, nodes, ray, limit, any_hit, materials, texels, textures, transmit_sheets, visibility, index, found);
#else
    return intersect_impl(p, geometry, nodes, ray, limit, any_hit, materials, texels, textures, transmit_sheets, visibility, index, found);
#endif
}
bool intersect(device const Primitive *p, device const IntersectionPrimitive *geometry, device const Node *nodes, Ray ray, float limit,
               bool any_hit, thread Hit &hit, device const Material *materials,
               device const uint *texels, device const uint4 *textures NATIVE_PARAMETER) {
#if LUMEN_NATIVE_TRAVERSAL
    if (!any_hit) return intersect_native(native, p, geometry, ray, limit, hit, materials, texels, textures);
#endif
    float visibility = 1;
    uint index;
    SurfaceIntersection found;
    if (!closest_hit(p, geometry, nodes, ray, limit, any_hit, materials, texels, textures, false, visibility, index, found NATIVE_ARGUMENT))
        return false;
    // Only the nearest accepted surface needs shading attributes. Masked surfaces
    // and transmitting sheets evaluate them during traversal.
    if (!any_hit) hit = surface_hit(p[index], geometry_at(p, geometry, index), ray, index, found);
    return true;
}
float shadow_transmittance(device const Primitive *p, device const IntersectionPrimitive *geometry, device const Node *nodes, Ray ray, float limit,
                           device const Material *materials, device const uint *texels, device const uint4 *textures NATIVE_PARAMETER) {
    float visibility = 1;
    uint index;
    SurfaceIntersection found;
    bool blocked = closest_hit(p, geometry, nodes, ray, limit, true, materials, texels, textures, true, visibility, index, found NATIVE_ARGUMENT);
    return blocked ? 0 : visibility;
}
float3 base_color(Material m, float3 p) {
    float3 q = p * m.detail.x;
    float k = 1;
    switch (uint(m.detail.y)) {
    case 1: {
        float t = abs(sin(q.x * 1.7f + q.z * 2.2f + 2 * sin(q.z * .7f + q.x * .5f) +
                          .3f * sin(q.x * 9 + q.z * 7)));
        k = .58f + .42f * pow(t, .18f);
        break;
    }
    case 2:
        k = .68f + .25f * sin(q.x * 3 + .7f * sin(q.z * .8f) + .25f * sin(q.z * 3)) +
            .07f * sin(q.x * 47 + q.z);
        break;
    case 3:
        k = (int(floor(q.x) + floor(q.z)) & 1) == 0 ? 1 : .35f;
        break;
    }
    return m.base.xyz * k;
}
float smith(float n, float a2) { return 2 * n / max(n + sqrt(a2 + (1 - a2) * n * n), 1e-10f); }
float3 eval(Material m, float3 color, float3 n, float3 wo, float3 wi, thread float &pdf) {
    float nv = max(dot(n, wo), 0.0f), nl = dot(n, wi);
    pdf = 0;
    if (nv <= 0 || nl == 0)
        return float3(0);
    if (nl < 0) {
        pdf = -nl * m.absorption.w / PI;
        return color * (m.absorption.w / PI);
    }
    float3 hv = wi + wo;
    if (dot(hv, hv) < 1e-20f)
        return float3(0);
    float3 h = normalize(hv);
    float nh = max(dot(n, h), 0.0f), vh = max(dot(wo, h), 0.0f);
    float alpha = max(m.surface.x, .025f);
    alpha *= alpha;
    float a2 = alpha * alpha;
    float q = nh * nh * (a2 - 1) + 1;
    float d = a2 / PI / max(q * q, 1e-16f), g1 = smith(nv, a2), g2 = smith(nl, a2);
    float3 f0 = mix(float3(.04f), color, m.surface.y), f = f0 + (1 - f0) * pow(1 - vh, 5.0f);
    float spec_p = .25f + .5f * m.surface.y;
    pdf = (spec_p * d * g1 / max(4 * nv, 1e-12f) + (1 - spec_p) * nl / PI) * (1 - m.absorption.w);
    float3 brdf = (1 - f) * color * ((1 - m.surface.y) / PI) + f * (d * g1 * g2 / max(4 * nv * nl, 1e-12f));
    if (m.finish.x > 0) {
        // Fibres that stand out catch the light at the rim; see `Material::eval`.
        constexpr float tight = 2.5f;
        float around = pow(sqrt(max(1 - nh * nh, 0.0f)), tight);
        float fuzz = (2 + tight) * around / (2 * PI) / (4 * (nl + nv - nl * nv));
        // What they catch does not reach the weave.
        float2 rim = 1 - float2(nl, nv), below = 1 - .7f * m.finish.x * rim * rim * rim;
        brdf = brdf * (below.x * below.y) + (color + 1) * (.5f * m.finish.x * fuzz);
    }
    return brdf * (1 - m.absorption.w);
}
template <typename R> float3 bsdf_sample(Material m, float3 n, float3 wo, thread R &rng) {
    if (m.absorption.w > 0 && random_float(rng) < m.absorption.w) {
        float2 d = disk(rng);
        return -to_world(float3(d, sqrt(max(0.0f, 1 - dot(d, d)))), n);
    }
    float lobe = random_float(rng);
    begin_stage(rng, 3);
    if (lobe >= .25f + .5f * m.surface.y) {
        float2 d = disk(rng);
        return to_world(float3(d, sqrt(max(0.0f, 1 - dot(d, d)))), n);
    }
    float3 t = tangent(n), b = cross(n, t);
    float alpha = max(m.surface.x, .025f);
    alpha *= alpha;
    float3 vh = normalize(float3(alpha * dot(wo, t), alpha * dot(wo, b), dot(wo, n)));
    float l = vh.x * vh.x + vh.y * vh.y;
    float3 t1 = l > 0 ? float3(-vh.y, vh.x, 0) / sqrt(l) : float3(1, 0, 0), t2 = cross(vh, t1);
    float2 xy = disk(rng);
    float s = .5f * (1 + vh.z);
    xy.y = (1 - s) * sqrt(max(0.0f, 1 - xy.x * xy.x)) + s * xy.y;
    float3 nh = xy.x * t1 + xy.y * t2 + sqrt(max(0.0f, 1 - dot(xy, xy))) * vh;
    float3 h = to_world(normalize(float3(alpha * nh.x, alpha * nh.y, max(nh.z, 0.0f))), n);
    return normalize(-wo + 2 * dot(wo, h) * h);
}
struct LightPoint {
    float3 position, normal, emission;
    float area; // Zero marks a direction of the environment.
    float solid_angle;
};
float fresnel(float c, float ei, float et) {
    float st = ei / et * sqrt(max(0.0f, 1 - c * c));
    if (st >= 1)
        return 1;
    float ct = sqrt(1 - st * st);
    float rs = (ei * c - et * ct) / (ei * c + et * ct),
          rp = (et * c - ei * ct) / (et * c + ei * ct);
    return .5f * (rs * rs + rp * rp);
}
float light_prob(device const Light *lights, uint i) {
    return lights[i].cdf - (i == 0 ? 0 : lights[i - 1].cdf);
}
#if LUMEN_LIGHT_GRID
// Visibility-aware light selection; see light_grid.rs for the tables.
struct LightGrid {
    packed_float3 origin;
    float inverse_size;
    uint mask, clusters, cells, rows, firsts, starts;
    uint sky_nodes, sky_leaves, sky_width, sky_height, sky_first;
    float nearest;
    uint guides, pad0, pad1, pad2;
};
#ifndef GUIDE_SHARE
#define GUIDE_SHARE .5f
#endif
#define GUIDE_RINGS 8
#define GUIDE_SECTORS 16
#define GUIDE_BINS (GUIDE_RINGS * GUIDE_SECTORS)
uint light_grid_facing(float3 normal) {
    float3 a = abs(normal);
    uint axis = a.x >= a.y && a.x >= a.z ? 0 : (a.y >= a.z ? 1 : 2);
    return all(normal == 0) ? 6 : axis * 2 + (normal[axis] < 0 ? 1 : 0);
}
// Distribution for a surface facing `normal`, or for a point in a medium if it is zero.
uint light_grid_row(device const uint *grid, float3 position, float3 normal) {
    device const LightGrid &header = *(device const LightGrid *)grid;
    float3 cell = floor((position - float3(header.origin)) * header.inverse_size);
    if (any(cell < 0) || any(cell >= 2048)) return 0;
    uint facing = light_grid_facing(normal);
    uint3 c = uint3(cell);
    // Fine cell first, then the coarse one around it.
    for (uint level = any(c >= 512) ? 1 : 0; level < 2; level++) {
        uint3 at = level == 0 ? c : c >> 2;
        uint key = at.x | (at.y << 9) | (at.z << 18) | (facing << 27) | (level << 30);
        for (uint slot = hash32(key) & header.mask;; slot = (slot + 1) & header.mask) {
            uint stored = grid[header.cells + 2 * slot];
            if (stored == key) return grid[header.cells + 2 * slot + 1];
            if (stored == 0xffffffffu) break;
        }
    }
    return 0;
}
float light_grid_prob(device const uint *grid, device const Light *lights, uint row, uint i) {
    device const LightGrid &header = *(device const LightGrid *)grid;
    device const float *cdf = (device const float *)grid + header.rows + row * header.clusters;
    uint cluster = lights[i].pad >> 16;
    float inside = lights[i].cdf - (i == grid[header.starts + cluster] ? 0 : lights[i - 1].cdf);
    return (cdf[cluster] - (cluster == 0 ? 0 : cdf[cluster - 1])) * inside;
}
uint light_grid_pick(device const uint *grid, device const Light *lights, uint row, float pick) {
    device const LightGrid &header = *(device const LightGrid *)grid;
    device const float *cdf = (device const float *)grid + header.rows + row * header.clusters;
    uint lo = 0, hi = header.clusters - 1;
    while (lo < hi) {
        uint mid = (lo + hi) / 2;
        if (cdf[mid] < pick) lo = mid + 1; else hi = mid;
    }
    float before = lo == 0 ? 0 : cdf[lo - 1];
    pick = clamp((pick - before) / max(cdf[lo] - before, 1e-20f), 0.0f, 1.0f);
    uint first = grid[header.starts + lo], last = grid[header.starts + lo + 1] - 1;
    while (first < last) {
        uint mid = (first + last) / 2;
        if (lights[mid].cdf < pick) first = mid + 1; else last = mid;
    }
    return first;
}
// Patch of a light primitive containing the given barycentrics.
uint light_grid_find(device const uint *grid, device const Light *lights, uint light, float2 uv) {
    device const LightGrid &header = *(device const LightGrid *)grid;
    uint first = grid[header.firsts + light], level = lights[first].pad & 7;
    if (level == 0) return first;
    uint side = 1u << level;
    float2 scaled = clamp(uv, 0.0f, 1.0f) * float(side);
    uint row = min(uint(scaled.y), side - 1), column = min(uint(scaled.x), side - 1 - row);
    bool inverted = scaled.x - float(column) + scaled.y - float(row) > 1 && column + row + 1 < side;
    return first + row * (2 * side - row) + 2 * column + (inverted ? 1 : 0);
}
// Bounce directions: equal-area bins of the hemisphere around the region's axis.
device const float *light_guide(device const uint *grid, uint row) {
    return (device const float *)grid + ((device const LightGrid *)grid)->guides + (row - 1) * GUIDE_BINS;
}
bool light_guide_known(device const uint *grid, uint row) {
    return row > 0 && light_guide(grid, row)[GUIDE_BINS - 1] > 0;
}
float3 light_guide_direction(uint bin, uint facing, float2 jitter) {
    uint axis = facing / 2;
    float c = (float(bin / GUIDE_SECTORS) + jitter.x) / GUIDE_RINGS;
    float angle = 2 * PI * (float(bin % GUIDE_SECTORS) + jitter.y) / GUIDE_SECTORS, s = sqrt(max(0.0f, 1 - c * c));
    float3 direction;
    direction[axis] = facing & 1 ? -c : c;
    direction[(axis + 1) % 3] = s * cos(angle);
    direction[(axis + 2) % 3] = s * sin(angle);
    return direction;
}
float light_guide_pdf(device const uint *grid, uint row, uint facing, float3 direction) {
    uint axis = facing / 2;
    float c = facing & 1 ? -direction[axis] : direction[axis];
    if (c < 0) return 0;
    float turn = fract(atan2(direction[(axis + 2) % 3], direction[(axis + 1) % 3]) / (2 * PI) + 1);
    uint bin = min(uint(c * GUIDE_RINGS), GUIDE_RINGS - 1u) * GUIDE_SECTORS + min(uint(turn * GUIDE_SECTORS), GUIDE_SECTORS - 1u);
    device const float *cdf = light_guide(grid, row);
    return (cdf[bin] - (bin == 0 ? 0 : cdf[bin - 1])) * (GUIDE_BINS / (2 * PI));
}
template <typename R> float3 light_guide_sample(device const uint *grid, uint row, uint facing, thread R &rng) {
    device const float *cdf = light_guide(grid, row);
    float pick = max(random_float(rng), 1e-7f);
    uint lo = 0, hi = GUIDE_BINS - 1;
    while (lo < hi) {
        uint mid = (lo + hi) / 2;
        if (cdf[mid] < pick) lo = mid + 1; else hi = mid;
    }
    begin_stage(rng, 3);
    float x = random_float(rng), y = random_float(rng);
    return light_guide_direction(lo, facing, float2(x, y));
}
// Environment patch containing a direction, mapped as in environment_radiance.
uint light_grid_sky(device const uint *grid, constant Params &params, float3 direction) {
    device const LightGrid &header = *(device const LightGrid *)grid;
    float4 q = params.environment_orientation;
    float3 local = direction + 2 * cross(q.xyz, cross(q.xyz, direction) + q.w * direction);
    float u = atan2(local.z, local.x) / (2 * PI) + .5f + params.environment.z / (2 * PI);
    uint x = min(uint(fract(u) * float(header.sky_width)), header.sky_width - 1);
    uint y = min(uint(acos(clamp(local.y, -1.0f, 1.0f)) / PI * float(header.sky_height)), header.sky_height - 1);
    uint node = 0;
    while (true) {
        uint child = grid[header.sky_nodes + 2 * node], split = grid[header.sky_nodes + 2 * node + 1];
        if (child >= 0x80000000u) return header.sky_first + (child & 0x7fffffffu);
        bool second = split >= 0x80000000u ? y >= (split & 0x7fffffffu) : x >= split;
        node = child + (second ? 1 : 0);
    }
}
// Uniform direction inside an environment patch.
template <typename R> float3 light_grid_sky_direction(device const uint *grid, constant Params &params, device const Light &light, thread R &rng) {
    device const LightGrid &header = *(device const LightGrid *)grid;
    device const uint *rect = grid + header.sky_leaves + 4 * (light.pad & 0xffff);
    float u = (float(rect[0]) + random_float(rng) * float(rect[2])) / float(header.sky_width);
    float angle = (u - .5f) * 2 * PI - params.environment.z;
    float top = PI * float(rect[1]) / float(header.sky_height), span = PI * float(rect[3]) / float(header.sky_height);
    // Equal solid angle: cosines are uniform between both edges.
    float middle = top + .5f * span, edge = 2 * sin(middle) * sin(.5f * span), v = random_float(rng);
    float theta = span < .01f ? top + v * span : acos(clamp(cos(top) - v * edge, -1.0f, 1.0f));
    float3 local = float3(sin(theta) * cos(angle), cos(theta), sin(theta) * sin(angle));
    float4 q = params.environment_orientation * float4(-1, -1, -1, 1);
    return normalize(local + 2 * cross(q.xyz, cross(q.xyz, local) + q.w * local));
}
#endif
// Restrict a light triangle to the patch its record selects.
void light_patch(device const Light &light, thread Geometry &g) {
#if LUMEN_LIGHT_GRID
    if (g.info.x == 0 || (light.pad & 7) == 0) return;
    float scale = 1.0f / float(1u << (light.pad & 7));
    float3 a = g.p1.xyz * scale, b = g.p2.xyz * scale;
    float3 corner = g.p0.xyz + a * float((light.pad >> 3) & 31) + b * float((light.pad >> 8) & 31);
    bool inverted = ((light.pad >> 13) & 1) != 0;
    g.p0.xyz = inverted ? corner + a + b : corner;
    g.p1.xyz = inverted ? -a : a;
    g.p2.xyz = inverted ? -b : b;
#endif
}
// info: first word, width, height, and value table (0: floats, 1: shared exponent). The top
// bit of the table marks grey textures, of one byte per texel.
float3 texture_texel(device const uint *texels, uint4 info, int x, int y) {
    // Bilinear footprints reach at most one texel past either edge.
    uint column = uint(x < 0 ? x + int(info.y) : (x >= int(info.y) ? x - int(info.y) : x));
    uint row = uint(y < 0 ? y + int(info.z) : (y >= int(info.z) ? y - int(info.z) : y));
    device const float *values = (device const float *)texels;
    if (info.w == 0) {
        uint at = info.x + (row * info.y + column) * 4;
        return float3(values[at], values[at + 1], values[at + 2]);
    }
    // Eight-bit texels lie in blocks of four by four.
    uint block = (row >> 2) * ((info.y + 3) >> 2) + (column >> 2);
    bool grey = info.w >> 31;
    uint word = texels[info.x + (grey ? (block << 2) + (row & 3) : (block << 4) + ((row & 3) << 2) + (column & 3))];
    if (info.w == 1) {
        uint exponent = word >> 24;
        float scale = exponent < 10 ? 0.0f : as_type<float>((exponent - 9) << 23);
        return float3(word & 255, (word >> 8) & 255, (word >> 16) & 255) * scale;
    }
    device const float *table = values + (info.w & 0x7fffffffu);
    if (grey) return float3(table[(word >> (8 * (column & 3))) & 255]);
    return float3(table[word & 255], table[(word >> 8) & 255], table[(word >> 16) & 255]);
}
float3 texture_sample(device const uint *texels, device const uint4 *textures, uint index,
                      float2 uv) {
    uint4 info = textures[index];
    float x = fract(uv.x) * float(info.y) - .5f;
    float y = (1 - fract(uv.y)) * float(info.z) - .5f;
    int ix = int(floor(x)), iy = int(floor(y));
    float3 a =
        mix(texture_texel(texels, info, ix, iy), texture_texel(texels, info, ix + 1, iy), fract(x));
    float3 b = mix(texture_texel(texels, info, ix, iy + 1),
                   texture_texel(texels, info, ix + 1, iy + 1), fract(x));
    return mix(a, b, fract(y));
}
float3 environment_radiance(float3 direction, constant Params &params,
                            device const uint *texels, device const uint4 *textures) {
    if (params.environment.x > 0) {
        uint index = uint(params.environment.x) - 1;
        float4 q = params.environment_orientation;
        float3 local = direction + 2 * cross(q.xyz, cross(q.xyz, direction) + q.w * direction);
        float u = atan2(local.z, local.x) / (2 * PI) + .5f + params.environment.z / (2 * PI);
        float v = 1 - acos(clamp(local.y, -1.0f, 1.0f)) / PI;
        float half_texel = .5f / float(textures[index].z);
        float3 radiance = texture_sample(texels, textures, index, float2(u, clamp(v, half_texel, 1 - half_texel))) * params.environment.y;
        float t = params.environment.w > 0 ? clamp(direction.y / params.environment.w, 0.0f, 1.0f) : 1.0f;
        return mix(params.horizon.xyz, radiance, t * t * (3 - 2 * t));
    }
    return mix(params.horizon.xyz, params.sky.xyz, clamp(direction.y * .5f + .5f, 0.0f, 1.0f));
}
float2 surface_uv(Material material, Hit hit) {
    if (material.detail.w >= 0)
        return hit.uv * material.detail.w;
    float3 n = abs(hit.n);
    float2 uv = n.y >= n.x && n.y >= n.z ? hit.p.xz : (n.x > n.z ? hit.p.zy : hit.p.xy);
    return uv * -material.detail.w;
}
float2 grain_uv(Material material, float3 normal, float3 p) {
    float3 n = abs(normal);
    return (n.y >= n.x && n.y >= n.z ? p.xz : (n.x > n.z ? p.zy : p.xy)) * material.grain.y;
}
// Relief of the material itself, laid over the model's own maps.
void grain_shading(Material material, thread Hit &hit, float3 smooth_normal, float3 outgoing,
                   device const uint *texels, device const uint4 *textures) {
    if (material.grain.x < 1)
        return;
    float3 texel = texture_sample(texels, textures, uint(material.grain.x) - 1,
                                  grain_uv(material, smooth_normal, hit.p));
    float2 slope = (texel.xy * 2 - 1) * material.grain.z;
    float3 n = abs(smooth_normal), t, b;
    if (n.y >= n.x && n.y >= n.z) {
        t = float3(1, 0, 0);
        b = float3(0, 0, 1);
    } else if (n.x > n.z) {
        t = float3(0, 0, 1);
        b = float3(0, 1, 0);
    } else {
        t = float3(1, 0, 0);
        b = float3(0, 1, 0);
    }
    float3 candidate = normalize(hit.n + t * slope.x + b * slope.y);
    if (dot(candidate, hit.g) > .05f && dot(candidate, outgoing) > .05f)
        hit.n = candidate;
}
void mapped_shading(thread Material &material, thread Hit &hit, float3 outgoing,
                     device const Primitive *primitives, device const IntersectionPrimitive *geometry,
                     device const uint *texels, device const uint4 *textures) {
    if (material.surface.z > .5f || all(material.maps == uint4(0)))
        return;
    float2 uv = surface_uv(material, hit);
    if (material.maps.y > 0)
        material.surface.x *=
            clamp(texture_sample(texels, textures, material.maps.y - 1, uv).x, 0.0f, 1.0f);
    if (material.maps.z > 0)
        material.surface.y *=
            clamp(texture_sample(texels, textures, material.maps.z - 1, uv).x, 0.0f, 1.0f);
    if (material.maps.x == 0)
        return;
    float3 mapped = texture_sample(texels, textures, material.maps.x - 1, uv) * 2 - 1;
    device const Primitive &p = primitives[hit.primitive];
    Geometry g = geometry_at(primitives, geometry, hit.primitive);
    float3 t, b;
    if (material.detail.w < 0) {
        float3 n = abs(hit.n);
        if (n.y >= n.x && n.y >= n.z) {
            t = float3(1, 0, 0);
            b = float3(0, 0, 1);
        } else if (n.x > n.z) {
            t = float3(0, 0, 1);
            b = float3(0, 1, 0);
        } else {
            t = float3(1, 0, 0);
            b = float3(0, 1, 0);
        }
    } else if (g.info.x == 1) {
        float2 du = vertex_uv1(p) - vertex_uv0(p), dv = vertex_uv2(p) - vertex_uv0(p);
        float determinant = du.x * dv.y - du.y * dv.x;
        if (abs(determinant) <= 1e-10f)
            return;
        t = (g.p1.xyz * dv.y - g.p2.xyz * du.y) / determinant;
        b = (g.p2.xyz * du.x - g.p1.xyz * dv.x) / determinant;
    } else
        return;
    t -= hit.n * dot(hit.n, t);
    if (dot(t, t) < 1e-20f)
        return;
    t = normalize(t);
    b = cross(hit.n, t) * (dot(cross(hit.n, t), b) < 0 ? -1.0f : 1.0f);
    float3 candidate = normalize(t * mapped.x + b * mapped.y + hit.n * max(mapped.z, .01f));
    if (dot(candidate, hit.g) > .05f && dot(candidate, outgoing) > .05f)
        hit.n = candidate;
}
// Returns how the surface leans near a rounded edge.
float4 surface_shading(thread Material &material, thread Hit &hit, float3 outgoing,
                       device const Primitive *primitives, device const IntersectionPrimitive *geometry,
                       device const uint *texels, device const uint4 *textures) {
    float3 smooth_normal = hit.n;
    mapped_shading(material, hit, outgoing, primitives, geometry, texels, textures);
    grain_shading(material, hit, smooth_normal, outgoing, texels, textures);
    float4 lean = 0;
    if (material.finish.w > 0) {
        lean = edge_lean(primitives[hit.primitive], geometry_at(primitives, geometry, hit.primitive), hit, material.finish.w);
        if (any(lean.xyz != 0)) hit.n = turned_normal(hit.n, lean.xyz, outgoing);
    }
    return lean;
}
float3 surface_color(Material material, Hit hit, device const uint *texels,
                     device const uint4 *textures) {
    float3 color = base_color(material, hit.p);
    if (material.grain.x >= 1) {
        float tone = texture_sample(texels, textures, uint(material.grain.x) - 1,
                                    grain_uv(material, hit.n, hit.p)).z;
        color *= max(1 + (tone * 2 - 1) * material.grain.w, 0.0f);
    }
    if (material.detail.z < 1)
        return min(color, float3(1));
    float2 uv = hit.uv * material.detail.w;
    if (material.detail.w < 0) {
        float3 n = abs(hit.n);
        uv = n.y >= n.x && n.y >= n.z ? hit.p.xz : (n.x > n.z ? hit.p.zy : hit.p.xy);
        uv *= -material.detail.w;
    }
    return min(color * mix(float3(1), texture_sample(texels, textures, uint(material.detail.z) - 1, uv),
                           material.base.w),
               float3(1));
}
bool medium_interval(Medium medium, Ray ray, float limit, thread float &near, thread float &far) {
    near = 0;
    far = limit;
    for (uint axis = 0; axis < 3; axis++) {
        if (abs(ray.d[axis]) < 1e-20f) {
            if (ray.o[axis] < medium.lo[axis] || ray.o[axis] > medium.hi[axis])
                return false;
        } else {
            float a = (medium.lo[axis] - ray.o[axis]) / ray.d[axis];
            float b = (medium.hi[axis] - ray.o[axis]) / ray.d[axis];
            near = max(near, min(a, b));
            far = min(far, max(a, b));
        }
    }
    return far > near;
}
float noise_lattice(int3 cell) {
    return float(hash32(uint(cell.x) * 73856093u ^ uint(cell.y) * 19349663u ^
                        uint(cell.z) * 83492791u) >>
                 8) /
           16777216.0f;
}
float value_noise3(float3 position) {
    int3 cell = int3(floor(position));
    float3 f = fract(position);
    float3 t = f * f * (3 - 2 * f);
    float layers[2];
    for (int z = 0; z < 2; z++) {
        float rows[2];
        for (int y = 0; y < 2; y++)
            rows[y] =
                mix(noise_lattice(cell + int3(0, y, z)), noise_lattice(cell + int3(1, y, z)), t.x);
        layers[z] = mix(rows[0], rows[1], t.y);
    }
    return mix(layers[0], layers[1], t.z);
}
// Gloss and lean of a surface at a point; see `Material::uneven`.
float3 uneven(thread Material &m, float3 n, float3 p) {
    float amount = m.finish.y;
    if (amount <= 0) return n;
    float gloss = 1.2f * (value_noise3(p * 13) - .5f) + .8f * (value_noise3(p * 61) - .5f);
    m.surface.x = clamp(m.surface.x * (1 + amount * gloss), 0.0f, 1.0f);
    float polish = 1 - 2 * m.surface.x;
    if (polish <= 0) return n;
    float3 q = p * 5;
    float3 lean = float3(value_noise3(q), value_noise3(q + 17.3f), value_noise3(q + 41.9f)) - .5f;
    return normalize(n + lean * (.05f * amount * polish));
}
float incense_density(Medium medium, float3 position) {
    float3 source = float3(medium.parameters.x, medium.lo.y, medium.parameters.y);
    float3 local = (position - source) / medium.parameters.z;
    float t = local.y;
    if (t < 0 || t >= 1 || abs(local.x) >= .28f || abs(local.z) >= .28f)
        return 0;
    float curl = smoothstep(.10f, .60f, t);
    float x = local.x - (.10f * t + .07f * curl * sin(11 * t));
    float z = local.z - (.035f * t + .045f * curl * sin(14 * t + .6f));
    float angle = 10 * t + 1.4f * sin(7 * t);
    float sine = sin(angle), cosine = cos(angle);
    float radius = .0032f + .010f * t + .036f * t * t;
    float u = (cosine * x + sine * z) / radius;
    float v = (-sine * x + cosine * z) / radius;
    float core = exp(-2 * (u * u / .36f + v * v));
    float secondary = .35f * curl * exp(-2 * ((u - .85f) * (u - .85f) / .25f + v * v));
    float modulation = .75f + .25f * value_noise3(local * float3(45, 18, 45));
    float fade = 1 - smoothstep(.65f, 1.0f, t);
    return clamp((core + secondary) * modulation * fade * .85f / (1 + 3 * t), 0.0f, 1.0f);
}
float medium_density(Medium medium, float3 position) {
    if (medium.scattering.w == 0)
        return 1;
    if (medium.scattering.w == 2)
        return incense_density(medium, position);
    if (medium.scattering.w == 3)
        return 1 - medium.parameters.y + medium.parameters.y * value_noise3(position / medium.parameters.x);
    float3 center = (medium.lo.xyz + medium.hi.xyz) * .5f;
    float3 half_size = (medium.hi.xyz - medium.lo.xyz) * .5f;
    float3 q = (position - center) / half_size;
    float shape = length((q - float3(0, -.2f, 0)) / float3(.65f, .5f, .65f)) - 1;
    shape = min(shape, length((q - float3(-.45f, -.15f, .05f)) / float3(.42f, .5f, .5f)) - 1);
    shape = min(shape, length((q - float3(-.12f, .22f, -.05f)) / float3(.4f, .68f, .45f)) - 1);
    shape = min(shape, length((q - float3(.42f, 0, 0)) / float3(.44f, .6f, .48f)) - 1);
    float3 p = position * medium.parameters.x;
    float noise =
        .55f * value_noise3(p) + .3f * value_noise3(p * 2.03f) + .15f * value_noise3(p * 4.07f);
    float density = clamp((-shape + .7f * (noise - .5f)) * 7, 0.0f, 1.0f);
    return density * density * (3 - 2 * density);
}
float medium_sample(Medium medium, Ray ray, float limit, thread uint &rng) {
    if (!has_volumes || medium.lo.w <= 0)
        return -1;
    float distance, end;
    if (!medium_interval(medium, ray, limit, distance, end))
        return -1;
    while (true) {
        distance += -log(1 - random_float(rng)) / medium.lo.w;
        if (distance >= end)
            return -1;
        if (medium.scattering.w == 0 ||
            random_float(rng) < medium_density(medium, ray.o + distance * ray.d))
            return distance;
    }
}
float medium_transmittance(Medium medium, Ray ray, float limit, thread uint &rng) {
    if (!has_volumes || medium.lo.w <= 0)
        return 1;
    float distance, end;
    if (!medium_interval(medium, ray, limit, distance, end))
        return 1;
    if (medium.scattering.w == 0)
        return exp(-medium.lo.w * (end - distance));
    // Residual ratio tracking integrates the uniform suspension component exactly.
    float residual = medium.scattering.w == 3 ? medium.parameters.y : 1.0f;
    float lower = 1 - residual;
    float weight = exp(-medium.lo.w * lower * (end - distance));
    if (residual == 0)
        return weight;
    while (true) {
        distance += -log(1 - random_float(rng)) / (medium.lo.w * residual);
        if (distance >= end)
            return weight;
        weight *= clamp(1 - (medium_density(medium, ray.o + distance * ray.d) - lower) / residual, 0.0f, 1.0f);
        if (weight == 0)
            return 0;
    }
}
float medium_phase(Medium medium, float cosine) {
    float g = medium.hi.w;
    return (1 - g * g) / (4 * PI * pow(max(1e-8f, 1 + g * g - 2 * g * cosine), 1.5f));
}
template <typename R> float3 sample_phase(Medium medium, float3 forward, thread R &rng) {
    float g = medium.hi.w, u = random_float(rng);
    float c;
    if (abs(g) < 1e-3f)
        c = 1 - 2 * u;
    else {
        float ratio = (1 - g * g) / (1 - g + 2 * g * u);
        c = (1 + g * g - ratio * ratio) / (2 * g);
    }
    c = clamp(c, -1.0f, 1.0f);
    float angle = 2 * PI * random_float(rng), s = sqrt(max(0.0f, 1 - c * c));
    return to_world(float3(s * cos(angle), s * sin(angle), c), forward);
}
// Uniform point on a light patch, or a far point in a direction of the environment.
template <typename R> LightPoint light_point(device const Primitive *primitives, device const IntersectionPrimitive *geometry,
                       device const Material *materials, device const Light &light, float3 from, constant Params &params,
                       device const uint *texels, device const uint4 *textures, thread R &rng
#if LUMEN_LIGHT_GRID
                       , device const uint *grid
#endif
) {
    LightPoint point;
#if LUMEN_LIGHT_GRID
    if (light.primitive == 0xffffffffu) {
        float3 direction = light_grid_sky_direction(grid, params, light, rng);
        return {from + direction * 1e6f, -direction, environment_radiance(direction, params, texels, textures), 0, light.area};
    }
#endif
    Geometry g = geometry_at(primitives, geometry, light.primitive);
    light_patch(light, g);
    if (g.info.x == 0) {
        point.normal = sphere_sample(rng);
        point.position = g.p0.xyz + point.normal * g.p0.w;
    } else {
        float u = sqrt(random_float(rng)), w = random_float(rng);
        point.position = g.p0.xyz + g.p1.xyz * (u * (1 - w)) + g.p2.xyz * (u * w);
        point.normal = normalize(cross(g.p1.xyz, g.p2.xyz));
    }
    point.emission = materials[g.info.y].emission.xyz;
    point.area = light.area;
    point.solid_angle = 0;
    return point;
}
// Density per unit solid angle of a point chosen uniformly on its patch.
float light_point_pdf(LightPoint point, float squared_distance, float cosine) {
    return point.area > 0 ? squared_distance / (cosine * point.area) : 1.0f / point.solid_angle;
}
#if LUMEN_STRATIFIED
#define DRAW_PARAMETER thread Stratified &draw,
#else
#define DRAW_PARAMETER thread uint &draw,
#endif
#if LUMEN_LIGHT_GRID
#define LIGHT_POINT_ARGUMENT , grid
#else
#define LIGHT_POINT_ARGUMENT
#endif
#if LUMEN_WAVEFRONT
// A light connection whose visibility is resolved by a separate kernel.
struct ShadowRequest {
    Ray ray;
    float distance;
    float3 weight;
    float light_pdf, scatter_pdf, cosine;
    bool valid, volume;
};
#endif
float3 volume_light(device const Primitive *primitives, device const IntersectionPrimitive *geometry, device const Node *nodes,
                    device const Material *materials, device const Light *lights,
                    constant Params &params, float3 position, float3 forward, float3 absorption, thread uint &rng, DRAW_PARAMETER
                    device const uint *texels, device const uint4 *textures CONNECT_PARAMETER) {
    if (params.config.z == 0)
        return float3(0);
    float choice = random_float(draw);
    begin_stage(draw, 1);
#if LUMEN_LIGHT_GRID
    light_row = light_grid_row(grid, position, float3(0));
    uint index = light_grid_pick(grid, lights, light_row, choice);
#else
    uint lo = 0, hi = params.config.z;
    while (lo < hi) {
        uint mid = (lo + hi) / 2;
        if (lights[mid].cdf < choice)
            lo = mid + 1;
        else
            hi = mid;
    }
    uint index = min(lo, params.config.z - 1);
#endif
    device const Light &light = lights[index];
    LightPoint point = light_point(primitives, geometry, materials, light, position, params, texels, textures, draw LIGHT_POINT_ARGUMENT);
    float3 light_position = point.position, normal = point.normal;
    float3 difference = light_position - position;
    float distance_squared = dot(difference, difference);
    float3 direction = normalize(difference);
    float cosine = abs(dot(normal, -direction));
    if (cosine < 1e-7f)
        return float3(0);
#if LUMEN_LIGHT_GRID
    float selection = light_grid_prob(grid, lights, light_row, index);
#else
    float selection = light_prob(lights, index);
#endif
    float pdf = selection * light_point_pdf(point, distance_squared, cosine);
    float phase = medium_phase(params.medium, dot(forward, direction));
    float3 target = offset(light_position, normal, -direction), shadow = target - position;
    Ray ray = {position, normalize(shadow)};
#if LUMEN_WAVEFRONT
    request = {ray, length(shadow), point.emission * exp(-absorption * length(shadow)),
               pdf, phase, phase, true, true};
    return float3(0);
#else
    float visibility = shadow_transmittance(primitives, geometry, nodes, ray, length(shadow) - 1e-5f,
                                           materials, texels, textures NATIVE_ARGUMENT);
    if (visibility <= 0)
        return float3(0);
    float transmittance = medium_transmittance(params.medium, ray, length(shadow), rng);
    return point.emission * exp(-absorption * length(shadow)) *
           (transmittance * visibility * phase * power(pdf, phase * visibility) / max(pdf, 1e-20f));
#endif
}
#ifndef LUMEN_MEDIA_STACK
#define LUMEN_MEDIA_STACK 16
#endif
struct PathState {
    Ray ray;
    float3 radiance, beta, prev_p;
    float prev_pdf, eta_scale;
    bool delta, scattered; // Scattered: some bounce so far spread light widely.
    uint depth, medium_count;
#if LUMEN_WAVEFRONT
    uint light_row; // Light distribution used at the previous scattering point.
#endif
#if !LUMEN_WAVEFRONT
    uint media[LUMEN_MEDIA_STACK];
#endif
};
void begin_path(thread PathState &path, Ray ray) {
    path.ray = ray;
    path.radiance = 0;
    path.beta = 1;
    path.prev_p = ray.o;
    path.prev_pdf = 0;
    path.eta_scale = 1;
    path.delta = true;
    path.scattered = false;
    path.depth = 0;
    path.medium_count = 0;
}
#if LUMEN_WAVEFRONT
struct HitRecord {
    float t, u, v;
    uint primitive;
};
#define STEP_PARAMETER , HitRecord record, device uint *media, thread ShadowRequest &request, device const uint *grid, uint pixel, uint sample
#else
#define STEP_PARAMETER NATIVE_PARAMETER
#endif
// Advance one path by one interaction. Returns false once the path is complete.
bool trace_step(device const Primitive *primitives, device const IntersectionPrimitive *geometry, device const Node *nodes,
             device const Material *mats, device const Light *lights, constant Params &params,
             thread PathState &path, thread uint &rng, device const uint *texels, device const uint4 *textures STEP_PARAMETER) {
    thread Ray &ray = path.ray;
    thread float3 &radiance = path.radiance, &beta = path.beta, &prev_p = path.prev_p;
    thread float &prev_pdf = path.prev_pdf, &eta_scale = path.eta_scale;
    thread bool &delta = path.delta;
    thread uint &depth = path.depth, &medium_count = path.medium_count;
#if LUMEN_WAVEFRONT
    thread uint &light_row = path.light_row;
#else
    thread uint *media = path.media;
#endif
#if LUMEN_STRATIFIED
        Stratified draw = stratified(pixel, sample, params.config.y, depth + 1, rng ^ 0xa511e9b3u);
#else
        thread uint &draw = rng;
#endif
        Hit h;
#if LUMEN_WAVEFRONT
        bool surface_found = record.primitive != 0xffffffffu;
        if (surface_found) {
            SurfaceIntersection found = {record.t, float2(record.u, record.v)};
            h = surface_hit(primitives[record.primitive], geometry_at(primitives, geometry, record.primitive), ray, record.primitive, found);
        }
#else
        bool surface_found =
            intersect(primitives, geometry, nodes, ray, INFINITY, false, h, mats, texels, textures NATIVE_ARGUMENT);
#endif
        uint dielectric = medium_count > 0 ? media[medium_count - 1] + 1 : 0;
        float3 absorption = dielectric > 0 ? mats[dielectric - 1].absorption.xyz : float3(0);
        bool active_medium = params.medium.parameters.w == float(dielectric);
        float collision = active_medium ? medium_sample(params.medium, ray,
                                                            surface_found ? h.t : INFINITY, rng)
                                            : -1;
        if (collision >= 0) {
            float3 position = ray.o + collision * ray.d;
            beta *= exp(-absorption * collision) * params.medium.scattering.xyz;
#if LUMEN_WAVEFRONT
            float3 arriving = beta;
#endif
            radiance += beta * volume_light(primitives, geometry, nodes, mats, lights, params, position,
                                            ray.d, absorption, rng, draw, texels, textures CONNECT_ARGUMENT);
#if LUMEN_WAVEFRONT
            request.weight *= arriving;
#endif
            begin_stage(draw, 3);
            float3 direction = sample_phase(params.medium, ray.d, draw);
            prev_pdf = medium_phase(params.medium, dot(ray.d, direction));
            prev_p = position;
            delta = false;
            path.scattered = true;
            ray = {position, direction};
            if (depth >= 3) {
                float survival = clamp(max3(beta) * eta_scale, .05f, .95f);
                if (random_float(rng) > survival)
                    return false;
                beta /= survival;
            }
            return ++depth < params.config.x;
        }
        if (!surface_found) {
            float weight = 1;
#if LUMEN_LIGHT_GRID
            if (!delta && ((device const LightGrid *)grid)->sky_nodes > 0) {
                uint i = light_grid_sky(grid, params, ray.d);
                weight = power(prev_pdf, light_grid_prob(grid, lights, light_row, i) / lights[i].area);
            }
#endif
            radiance += beta * environment_radiance(ray.d, params, texels, textures) * weight;
            return false;
        }
        if (medium_count > 0)
            beta *= exp(-absorption * h.t);
        Material m = mats[h.material];
        Hit shading_hit = h;
        float4 lean = surface_shading(m, shading_hit, -ray.d, primitives, geometry, texels, textures);
        if (path.scattered)
            m.surface.x = max(m.surface.x, params.adaptive.y);
        else
            shading_hit.n = uneven(m, shading_hit.n, h.p);
        if (max3(m.emission.xyz) > 0) {
            float weight = 1;
            uint lid = geometry_at(primitives, geometry, h.primitive).info.z;
            if (!delta && lid > 0) {
#if LUMEN_LIGHT_GRID
                uint i = light_grid_find(grid, lights, lid - 1, float2(record.u, record.v));
                float selection = light_grid_prob(grid, lights, light_row, i);
#else
                uint i = lid - 1;
                float selection = light_prob(lights, i);
#endif
                float c = abs(dot(h.g, -ray.d));
                float pdf = selection * dot(h.p - prev_p, h.p - prev_p) /
                            max(lights[i].area * c, 1e-12f);
                weight = power(prev_pdf, pdf);
            }
            radiance += beta * m.emission.xyz * weight;
            return false;
        }
        float3 n = shading_hit.n, wo = -ray.d;
        if (m.surface.z == 2) {
            float c = clamp(dot(h.g, wo), 0.0f, 1.0f);
            float transmission = thin_transmittance(c, m.surface.w);
            float3 direction = ray.d;
            // The photographer's filter takes part of the reflections away.
            float kept = depth == 0 ? 1 - m.finish.z : 1.0f;
            if (random_float(rng) < (1 - transmission) * kept) {
                direction += 2 * c * h.g;
                delta = true;
            } else {
                prev_pdf *= transmission;
            }
            ray = {offset(h.p, h.g, direction), direction};
        } else if (m.surface.z > .5f) {
            float ei = medium_count > 0 ? mats[media[medium_count - 1]].surface.w : 1;
            float et = h.front ? m.surface.w
                               : (medium_count > 1 ? mats[media[medium_count - 2]].surface.w : 1);
            float c = clamp(dot(h.g, wo), 0.0f, 1.0f), f = fresnel(c, ei, et);
            float3 direction;
            if (random_float(rng) < f)
                direction = ray.d + 2 * c * h.g;
            else {
                float eta = ei / et;
                float3 perp = eta * (ray.d + c * h.g);
                direction = perp - sqrt(max(0.0f, 1 - dot(perp, perp))) * h.g;
                beta *= eta * eta;
                eta_scale /= eta * eta;
                if (h.front) {
                    if (medium_count >= LUMEN_MEDIA_STACK)
                        return false;
                    media[medium_count++] = h.material;
                } else {
                    medium_count = medium_count > 0 ? medium_count - 1 : 0;
                }
            }
            ray = {offset(h.p, h.g, direction), normalize(direction)};
            delta = true;
        } else {
            float3 color = surface_color(m, h, texels, textures);
            // Opaque facets of a curved surface act from that surface.
            float3 from = h.p, side = h.g;
            if (m.absorption.w <= 0)
                curved_surface(primitives[h.primitive], geometry_at(primitives, geometry, h.primitive), h, from, side);
            // A rounded edge also gets the light that comes from behind its plane.
            if (any(lean.xyz != 0)) {
                from += h.g * lean.w;
                side = normalize(side + lean.xyz);
            }
#if LUMEN_LIGHT_GRID
            // Rough surfaces send half of their bounces where indirect light comes from.
            light_row = params.config.z > 0 ? light_grid_row(grid, h.p, h.g) : 0;
            uint facing = light_grid_facing(h.g);
            bool guided = m.surface.x > .25f && LUMEN_GUIDE && m.surface.y < .5f && light_guide_known(grid, light_row);
#endif
            if (params.config.z > 0) {
                float pick = random_float(draw);
                begin_stage(draw, 1);
#if LUMEN_LIGHT_GRID
                uint li = light_grid_pick(grid, lights, light_row, pick);
#else
                uint lo = 0, hi = params.config.z;
                while (lo < hi) {
                    uint mid = (lo + hi) / 2;
                    if (lights[mid].cdf < pick)
                        lo = mid + 1;
                    else
                        hi = mid;
                }
                uint li = min(lo, params.config.z - 1);
#endif
                device const Light &light = lights[li];
                LightPoint point = light_point(primitives, geometry, mats, light, from, params, texels, textures, draw LIGHT_POINT_ARGUMENT);
                float3 lp = point.position, ln = point.normal;
                float3 diff = lp - from;
                float dist2 = dot(diff, diff), dist = sqrt(dist2);
                float3 wi = diff / dist;
                float cl = abs(dot(ln, -wi)), c = abs(dot(n, wi));
                if (c > 0 && cl > 1e-7f && dot(n, wi) * dot(side, wi) > 0 &&
                    (dot(side, wi) > 0 || m.absorption.w > 0)) {
#if LUMEN_LIGHT_GRID
                    float selection = light_grid_prob(grid, lights, light_row, li);
#else
                    float selection = light_prob(lights, li);
#endif
                    float pdf = selection * light_point_pdf(point, dist2, cl), bsdf_pdf;
                    float3 f = eval(m, color, n, wo, wi, bsdf_pdf);
#if LUMEN_LIGHT_GRID
                    if (guided) bsdf_pdf = mix(bsdf_pdf, light_guide_pdf(grid, light_row, facing, wi), GUIDE_SHARE);
#endif
                    float3 origin = offset(from, h.g, h.g * sign(dot(side, wi))), end = offset(lp, ln, -wi),
                           shadow = end - origin;
                    Ray sr = {origin, normalize(shadow)};
#if LUMEN_WAVEFRONT
                    request = {sr, length(shadow), beta * exp(-absorption * length(shadow)) * f * point.emission,
                               pdf, bsdf_pdf, c, true, active_medium};
#else
                    float visibility = shadow_transmittance(primitives, geometry, nodes, sr, length(shadow) - 1e-5f,
                                                            mats, texels, textures NATIVE_ARGUMENT);
                    if (visibility > 0)
                        radiance += beta *
                                    exp(-absorption * length(shadow)) *
                                    (active_medium ? medium_transmittance(params.medium, sr, length(shadow), rng) : 1.0f) *
                                    visibility *
                                    f * point.emission *
                                    (c * power(pdf, bsdf_pdf * visibility) / max(pdf, 1e-20f));
#endif
                }
            }
#if LUMEN_LIGHT_GRID
            begin_stage(draw, 2);
            float3 wi = guided && random_float(draw) < GUIDE_SHARE ? light_guide_sample(grid, light_row, facing, draw) : bsdf_sample(m, n, wo, draw);
#else
            begin_stage(draw, 2);
            float3 wi = bsdf_sample(m, n, wo, draw);
#endif
            if (dot(n, wi) * dot(side, wi) <= 0 || (dot(wi, side) <= 0 && m.absorption.w <= 0))
                return false;
            float pdf;
            float3 f = eval(m, color, n, wo, wi, pdf);
#if LUMEN_LIGHT_GRID
            if (guided) pdf = mix(pdf, light_guide_pdf(grid, light_row, facing, wi), GUIDE_SHARE);
#endif
            if (pdf <= 1e-12f)
                return false;
            beta *= f * (abs(dot(n, wi)) / pdf);
            prev_pdf = pdf;
            prev_p = from;
            delta = false;
            path.scattered = path.scattered || pdf < 1.5f;
            ray = {offset(from, h.g, h.g * sign(dot(side, wi))), wi};
        }
        if (!all(isfinite(beta)) || max3(beta) <= 0)
            return false;
        if (depth >= 3) {
            float survival = clamp(max3(beta) * eta_scale, .05f, .95f);
            if (random_float(rng) > survival)
                return false;
            beta /= survival;
        }
    return ++depth < params.config.x;
}
uint compact_even_bits(uint value) {
    value &= 0x5555u;
    value = (value | (value >> 1)) & 0x3333u;
    value = (value | (value >> 2)) & 0x0f0fu;
    return (value | (value >> 4)) & 0x00ffu;
}
uint2 tile_coordinates(uint local_id, uint4 tile) {
#if LUMEN_MORTON_ORDER
    if (tile.z == 128 && tile.w == 128)
        return tile.xy + uint2(compact_even_bits(local_id), compact_even_bits(local_id >> 1));
#endif
    // Partial edge tiles retain their dense row-major coverage.
    return tile.xy + uint2(local_id % tile.z, local_id / tile.z);
}

template <typename R> Ray camera_ray(constant Params &params, uint id, thread R &rng) {
    uint x = id % params.image.x, y = id / params.image.x;
    float sx = 2 * (float(x) + random_float(rng)) / float(params.image.x) - 1,
          sy = 1 - 2 * (float(y) + random_float(rng)) / float(params.image.y);
    Camera c = params.camera;
    float3 d = c.forward.xyz + sx * c.right.w * c.right.xyz + sy * c.up.w * c.up.xyz;
    begin_stage(rng, 1);
    float2 xy = disk(rng);
    float3 o = (c.right.xyz * xy.x + c.up.xyz * xy.y) * c.origin.w;
    Ray ray = {c.origin.xyz + o, normalize(d * c.forward.w - o)};
    // A section starts the view at a height, under the ceilings.
    float section = params.adaptive.z;
    if (section > 0 && ray.o.y > section && ray.d.y < 0)
        ray.o += ray.d * ((section - ray.o.y) / ray.d.y);
    return ray;
}

#if !LUMEN_WAVEFRONT
kernel void
pathtrace(device const Primitive *primitives [[buffer(0)]], device const Node *nodes [[buffer(1)]],
          device const Material *materials [[buffer(2)]], device const Light *lights [[buffer(3)]],
          device float4 *film [[buffer(4)]], device float4 *moments [[buffer(5)]],
          constant Params &params [[buffer(6)]], device const uint *texels [[buffer(7)]],
          device const uint4 *textures [[buffer(8)]],
          device const IntersectionPrimitive *geometry [[buffer(9)]],
          NATIVE_BINDINGS uint local_id [[thread_position_in_grid]]) {
    NATIVE_CONTEXT
    if (local_id >= params.tile.z * params.tile.w)
        return;
    uint2 pixel = tile_coordinates(local_id, params.tile);
    uint id = pixel.y * params.image.x + pixel.x;
    if (id >= params.image.x * params.image.y)
        return;
    float4 sum = film[id], moment = moments[id];
    if (moment.z > 0)
        return;
    uint sample = params.image.z, rng = 0;
    PathState path;
    bool active = false;
    // Regeneration: a finished path immediately starts the pixel's next sample instead of
    // idling until the longest path in its SIMD group ends. Seeds and order are unchanged.
    while (true) {
        if (!active) {
            if (sample >= params.image.w)
                break;
            rng = hash32(id ^ hash32(sample + params.config.y * 747796405u)) | 1u;
            begin_path(path, camera_ray(params, id, rng));
            active = true;
        }
        while (trace_step(primitives, geometry, nodes, materials, lights, params, path, rng, texels, textures NATIVE_ARGUMENT)) {}
        active = false;
        sample++;
        float3 color = path.radiance;
        if (!all(isfinite(color))) {
            moment.w += 1;
            color = 0;
        }
        sum.xyz += color;
        sum.w += 1;
        if (params.adaptive.x > 0) {
            float l = lum(color), delta = l - moment.x;
            moment.x += delta / sum.w;
            moment.y += delta * (l - moment.x);
            if (sum.w >= float(params.config.w) && uint(sum.w) % 16 == 0) {
                float error = 1.96f * sqrt(moment.y / (sum.w - 1) / sum.w);
                if (error < params.adaptive.x * max(moment.x, .02f)) {
                    moment.z = 1;
                    break;
                }
            }
        }
    }
    film[id] = sum;
    moments[id] = moment;
}
#endif

// Navigation-only headlight preview. This kernel never contributes to the path-tracing film.
kernel void navigation_preview(
    device const Primitive *primitives [[buffer(0)]], device const Node *nodes [[buffer(1)]],
    device const Material *materials [[buffer(2)]], device float4 *film [[buffer(4)]],
    constant Params &params [[buffer(6)]], device const uint *texels [[buffer(7)]],
    device const uint4 *textures [[buffer(8)]], device const IntersectionPrimitive *geometry [[buffer(9)]],
    NATIVE_BINDINGS uint local_id [[thread_position_in_grid]]) {
    NATIVE_CONTEXT
    if (local_id >= params.tile.z * params.tile.w) return;
    uint2 pixel = tile_coordinates(local_id, params.tile);
    uint x = pixel.x, y = pixel.y;
    Camera c = params.camera;
    float sx = 2 * (float(x) + .5f) / float(params.image.x) - 1;
    float sy = 1 - 2 * (float(y) + .5f) / float(params.image.y);
    Ray ray = {c.origin.xyz, normalize(c.forward.xyz + sx * c.right.w * c.right.xyz + sy * c.up.w * c.up.xyz)};
    float3 tint = 1, result = 0;
    bool resolved = false;
    for (uint depth = 0; depth < 8; depth++) {
        Hit h;
        if (!intersect(primitives, geometry, nodes, ray, INFINITY, false, h, materials, texels, textures NATIVE_ARGUMENT)) {
            result += tint * max(float3(.12f), environment_radiance(ray.d, params, texels, textures));
            resolved = true;
            break;
        }
        Material m = materials[h.material];
        float facing = abs(dot(h.n, -ray.d));
        if (m.surface.z > .5f) {
            float edge = 1 - facing;
            result += tint * (.025f + .20f * edge * edge * edge);
            tint *= .92f;
            ray.o = offset(h.p, h.g, ray.d);
            continue;
        }
        result += tint * (surface_color(m, h, texels, textures) * (.18f + .82f * facing) + min(m.emission.xyz, float3(2)));
        resolved = true;
        break;
    }
    if (!resolved) result += tint * .12f;
    film[y * params.image.x + x] = float4(result, 1);
}
