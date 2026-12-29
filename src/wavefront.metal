// Wavefront path tracing. Appended to pathtrace.metal, whose sampling, material and
// medium functions it shares. Each kernel does one job over a compact queue of live
// paths, so short kernels keep many threads resident and finished paths cost nothing.
struct RayRecord {
    packed_float3 o;
    uint flags; // depth: bits 0-7, medium count: 8-12, specular: 13
    packed_float3 d;
    uint pixel;
};
struct PathRecord {
    packed_float3 beta;
    uint rng;
    packed_float3 radiance;
    float prev_pdf;
    packed_float3 prev_p;
    float eta_scale;
    uint sample, light_row, pad0, pad1;
};
struct ShadowRecord {
    packed_float3 o;
    float distance;
    packed_float3 d;
    uint slot;
    packed_float3 weight;
    float light_pdf;
    float scatter_pdf, cosine;
    uint rng, pad; // rng is zero outside participating media
};
struct Counters {
    atomic_uint active[2];
    atomic_uint shadows, done, next_item, finished;
};
struct WaveParams {
    uint current, item_count, fresh, group_size, tiles_x, tile_size, pad0, pad1;
};
#define LOAD(x) atomic_load_explicit(&(x), memory_order_relaxed)
#define STORE(x, v) atomic_store_explicit(&(x), v, memory_order_relaxed)

// One atomic per SIMD group; order inside the group is retained.
uint append(device atomic_uint &counter, bool push) {
    uint value = push ? 1 : 0, total = simd_sum(value), local = simd_prefix_exclusive_sum(value), base = 0;
    if (simd_is_first() && total > 0) base = atomic_fetch_add_explicit(&counter, total, memory_order_relaxed);
    return simd_broadcast_first(base) + local;
}
uint3 groups(uint count, uint size) { return uint3((count + size - 1) / size, 1, 1); }

kernel void wave_prepare_trace(device Counters &counters [[buffer(17)]], device uint4 *arguments [[buffer(18)]],
                               constant WaveParams &wave [[buffer(24)]]) {
    uint count = LOAD(counters.active[wave.current]);
    arguments[0].xyz = groups(count, wave.group_size);
    STORE(counters.active[1 - wave.current], 0);
    STORE(counters.shadows, 0);
    STORE(counters.done, 0);
    if (count == 0) STORE(counters.finished, 1);
}
kernel void wave_prepare_resolve(device Counters &counters [[buffer(17)]], device uint4 *arguments [[buffer(18)]],
                                 constant WaveParams &wave [[buffer(24)]]) {
    arguments[1].xyz = groups(LOAD(counters.shadows), wave.group_size);
    arguments[2].xyz = groups(LOAD(counters.done), wave.group_size);
}

kernel void wave_intersect(
    device const Primitive *primitives [[buffer(0)]], device const Node *nodes [[buffer(1)]],
    device const Material *materials [[buffer(2)]], device const uint *texels [[buffer(7)]],
    device const uint4 *textures [[buffer(8)]], device const IntersectionPrimitive *geometry [[buffer(9)]],
    NATIVE_BINDINGS device const RayRecord *rays [[buffer(13)]], device HitRecord *hits [[buffer(15)]],
    device Counters &counters [[buffer(17)]], device const uint *active [[buffer(19)]],
    constant WaveParams &wave [[buffer(24)]], uint id [[thread_position_in_grid]]) {
    NATIVE_CONTEXT
    if (id >= LOAD(counters.active[wave.current])) return;
    uint slot = active[id];
    Ray ray = {rays[slot].o, rays[slot].d};
    float visibility = 1;
    uint index;
    SurfaceIntersection found;
    bool hit = closest_hit(primitives, geometry, nodes, ray, INFINITY, false, materials, texels, textures,
                           false, visibility, index, found NATIVE_ARGUMENT);
    hits[slot] = hit ? HitRecord{found.t, found.barycentric.x, found.barycentric.y, index} : HitRecord{0, 0, 0, 0xffffffffu};
}

kernel void wave_shade(
    device const Primitive *primitives [[buffer(0)]], device const Node *nodes [[buffer(1)]],
    device const Material *materials [[buffer(2)]], device const Light *lights [[buffer(3)]],
    constant Params &params [[buffer(6)]], device const uint *texels [[buffer(7)]],
    device const uint4 *textures [[buffer(8)]], device const IntersectionPrimitive *geometry [[buffer(9)]],
    device RayRecord *rays [[buffer(13)]], device PathRecord *paths [[buffer(14)]],
    device const HitRecord *hits [[buffer(15)]], device uint *media [[buffer(16)]],
    device Counters &counters [[buffer(17)]], device const uint *active [[buffer(19)]],
    device uint *next [[buffer(20)]], device uint *done [[buffer(21)]],
    device ShadowRecord *shadows [[buffer(22)]], constant WaveParams &wave [[buffer(24)]],
    device const uint *grid [[buffer(26)]], uint id [[thread_position_in_grid]]) {
    if (id >= LOAD(counters.active[wave.current])) return;
    uint slot = active[id];
    RayRecord r = rays[slot];
    PathRecord record = paths[slot];
    PathState path;
    path.ray = {r.o, r.d};
    path.radiance = record.radiance;
    path.beta = record.beta;
    path.prev_p = record.prev_p;
    path.prev_pdf = record.prev_pdf;
    path.eta_scale = record.eta_scale;
    path.light_row = record.light_row;
    path.depth = r.flags & 255;
    path.medium_count = (r.flags >> 8) & 31;
    path.delta = (r.flags >> 13) & 1;
    path.scattered = (r.flags >> 14) & 1;
    uint rng = record.rng;
    ShadowRequest request;
    request.valid = false;
    bool alive = trace_step(primitives, geometry, nodes, materials, lights, params, path, rng, texels, textures,
                            hits[slot], media + slot * LUMEN_MEDIA_STACK, request, grid, r.pixel, record.sample);
    paths[slot].radiance = path.radiance;
    if (alive) {
        r.o = path.ray.o;
        r.d = path.ray.d;
        r.flags = path.depth | (path.medium_count << 8) | (path.delta ? 1u << 13 : 0) | (path.scattered ? 1u << 14 : 0);
        rays[slot] = r;
        paths[slot].beta = path.beta;
        paths[slot].rng = rng;
        paths[slot].prev_pdf = path.prev_pdf;
        paths[slot].prev_p = path.prev_p;
        paths[slot].eta_scale = path.eta_scale;
        paths[slot].light_row = path.light_row;
    }
    uint shadow = append(counters.shadows, request.valid);
    if (request.valid) {
        ShadowRecord s;
        s.o = request.ray.o;
        s.d = request.ray.d;
        s.distance = request.distance;
        s.slot = slot;
        s.weight = request.weight;
        s.light_pdf = request.light_pdf;
        s.scatter_pdf = request.scatter_pdf;
        s.cosine = request.cosine;
        // Transmittance tracking uses its own stream, independent of the path's.
        s.rng = request.volume ? hash32(rng ^ 0x9e3779b9u) | 1u : 0;
        shadows[shadow] = s;
    }
    uint live = append(counters.active[1 - wave.current], alive), complete = append(counters.done, !alive);
    if (alive) next[live] = slot;
    else done[complete] = slot;
}

kernel void wave_shadow(
    device const Primitive *primitives [[buffer(0)]], device const Node *nodes [[buffer(1)]],
    device const Material *materials [[buffer(2)]], constant Params &params [[buffer(6)]],
    device const uint *texels [[buffer(7)]], device const uint4 *textures [[buffer(8)]],
    device const IntersectionPrimitive *geometry [[buffer(9)]],
    NATIVE_BINDINGS device PathRecord *paths [[buffer(14)]], device Counters &counters [[buffer(17)]],
    device const ShadowRecord *shadows [[buffer(22)]], uint id [[thread_position_in_grid]]) {
    NATIVE_CONTEXT
    if (id >= LOAD(counters.shadows)) return;
    ShadowRecord s = shadows[id];
    Ray ray = {s.o, s.d};
    float visibility = shadow_transmittance(primitives, geometry, nodes, ray, s.distance - 1e-5f, materials, texels, textures NATIVE_ARGUMENT);
    if (visibility <= 0) return;
    uint rng = s.rng;
    float transmittance = rng != 0 ? medium_transmittance(params.medium, ray, s.distance, rng) : 1.0f;
    paths[s.slot].radiance = float3(paths[s.slot].radiance) + float3(s.weight) * (transmittance * visibility) *
        (s.cosine * power(s.light_pdf, s.scatter_pdf * visibility) / max(s.light_pdf, 1e-20f));
}

// Commit finished samples, then continue the same pixel or take the next one. A pixel is
// owned by one slot at a time: its samples accumulate in order and stay deterministic.
kernel void wave_regenerate(
    device float4 *film [[buffer(4)]], device float4 *moments [[buffer(5)]], constant Params &params [[buffer(6)]],
    device RayRecord *rays [[buffer(13)]], device PathRecord *paths [[buffer(14)]],
    device Counters &counters [[buffer(17)]], device uint *next [[buffer(20)]],
    device const uint *done [[buffer(21)]], device const uint *items [[buffer(23)]],
    constant WaveParams &wave [[buffer(24)]], device atomic_uint *tiles [[buffer(25)]],
    uint id [[thread_position_in_grid]]) {
    if (id >= LOAD(counters.done)) return;
    uint slot = done[id], pixel = 0, sample = 0;
    bool ready = false;
    if (!wave.fresh) {
        pixel = rays[slot].pixel;
        sample = paths[slot].sample + 1;
        float4 sum = film[pixel], moment = moments[pixel];
        float3 color = paths[slot].radiance;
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
                if (error < params.adaptive.x * max(moment.x, .02f)) moment.z = 1;
            }
        }
        film[pixel] = sum;
        moments[pixel] = moment;
        ready = sample < params.image.w && moment.z == 0;
        if (!ready)
            atomic_fetch_add_explicit(&tiles[pixel / params.image.x / wave.tile_size * wave.tiles_x +
                                             pixel % params.image.x / wave.tile_size], 1, memory_order_relaxed);
    }
    uint item = append(counters.next_item, !ready);
    while (!ready && item < wave.item_count) {
        pixel = items[item];
        sample = params.image.z;
        ready = moments[pixel].z == 0;
        if (!ready) {
            atomic_fetch_add_explicit(&tiles[pixel / params.image.x / wave.tile_size * wave.tiles_x +
                                             pixel % params.image.x / wave.tile_size], 1, memory_order_relaxed);
            item = atomic_fetch_add_explicit(&counters.next_item, 1, memory_order_relaxed);
        }
    }
    if (ready) {
        uint rng = hash32(pixel ^ hash32(sample + params.config.y * 747796405u)) | 1u;
#if LUMEN_STRATIFIED
        Stratified draw = stratified(pixel, sample, params.config.y, 0, rng ^ 0xa511e9b3u);
        Ray ray = camera_ray(params, pixel, draw);
#else
        Ray ray = camera_ray(params, pixel, rng);
#endif
        rays[slot] = {ray.o, 1u << 13, ray.d, pixel};
        paths[slot] = {float3(1), rng, float3(0), 0, ray.o, 1, sample, 0, 0, 0};
    }
    uint live = append(counters.active[wave.current], ready);
    if (ready) next[live] = slot;
}

#if LUMEN_LIGHT_GRID
// Measure which light clusters reach each region from a few of its surface points.
kernel void wave_light_test(
    device const Primitive *primitives [[buffer(0)]], device const Node *nodes [[buffer(1)]],
    device const Material *materials [[buffer(2)]], device const Light *lights [[buffer(3)]],
    constant Params &params [[buffer(6)]], device const uint *texels [[buffer(7)]],
    device const uint4 *textures [[buffer(8)]], device const IntersectionPrimitive *geometry [[buffer(9)]],
    NATIVE_BINDINGS device const float4 *vertices [[buffer(13)]], device packed_float3 *results [[buffer(14)]],
    constant uint4 &range [[buffer(24)]], device const uint *grid [[buffer(26)]],
    uint id [[thread_position_in_grid]]) {
    NATIVE_CONTEXT
    // range: first pair, pair count, points per region, tests.
    if (id >= range.y) return;
    uint pair = range.x + id;
    device const LightGrid &header = *(device const LightGrid *)grid;
    uint region = pair / header.clusters, cluster = pair % header.clusters;
    uint first = grid[header.starts + cluster], end = grid[header.starts + cluster + 1];
    uint rng = hash32(pair ^ 0x5bd1e995u) | 1u;
    float3 sum = 0;
    for (uint test = 0; test < range.w; test++) {
        uint at = 2 * (region * range.z + (test + cluster) % range.z);
        float3 position = vertices[at].xyz, normal = vertices[at + 1].xyz;
        float pick = random_float(rng);
        uint lo = first, hi = end - 1;
        while (lo < hi) {
            uint mid = (lo + hi) / 2;
            if (lights[mid].cdf < pick) lo = mid + 1; else hi = mid;
        }
        LightPoint point = light_point(primitives, geometry, materials, lights[lo], position, params, texels, textures, rng, grid);
        float3 difference = point.position - position;
        float squared = dot(difference, difference);
        float3 direction = normalize(difference);
        bool volume = all(normal == 0);
        float inside = lights[lo].cdf - (lo == first ? 0 : lights[lo - 1].cdf);
        // Contribution of this connection if its cluster were always selected.
        float value = lum(point.emission) * (volume ? 1.0f : max(dot(normal, direction), 0.0f)) / max(inside, 1e-20f);
        value *= point.area > 0 ? point.area * abs(dot(point.normal, direction)) / max(squared, header.nearest) : point.solid_angle;
        if (!(value > 0)) continue;
        sum.y += value * value;
        float3 origin = volume ? position : offset(position, normal, direction);
        float3 shadow = offset(point.position, point.normal, -direction) - origin;
        float distance = length(shadow);
        value *= shadow_transmittance(primitives, geometry, nodes, {origin, shadow / distance}, distance - 1e-5f,
                                      materials, texels, textures NATIVE_ARGUMENT);
        sum.x += value * value;
        sum.z += value;
    }
    results[pair] = sum / float(range.w);
}
// Find which regions each region sees, and how much of their light would arrive.
kernel void wave_gather_test(
    device const Primitive *primitives [[buffer(0)]], device const Node *nodes [[buffer(1)]],
    device const Material *materials [[buffer(2)]],
    device const uint *texels [[buffer(7)]],
    device const uint4 *textures [[buffer(8)]], device const IntersectionPrimitive *geometry [[buffer(9)]],
    NATIVE_BINDINGS device const float4 *vertices [[buffer(13)]], device uint2 *results [[buffer(14)]],
    constant uint4 &range [[buffer(24)]], device const uint *grid [[buffer(26)]],
    uint id [[thread_position_in_grid]]) {
    NATIVE_CONTEXT
    if (id >= range.y) return;
    // range.w: rays per bin.
    uint pair = range.x + id, k = pair % range.w, bin = pair / range.w % GUIDE_BINS, region = pair / range.w / GUIDE_BINS;
    uint rng = hash32(pair ^ 0x2545f491u) | 1u;
    uint2 result = 0;
    uint at = 2 * (region * range.z + (k + bin) % range.z);
    float3 position = vertices[at].xyz, normal = vertices[at + 1].xyz;
    uint facing = uint(vertices[at].w);
    float x = random_float(rng), y = random_float(rng);
    float3 direction = facing < 6 ? light_guide_direction(bin, facing, float2(x, y)) : float3(0);
    float cosine = dot(normal, direction);
    if (cosine > 0) {
        Ray ray = {offset(position, normal, direction), direction};
        // Look straight through a few layers of glass.
        for (uint layer = 0; layer < 5; layer++) {
            Hit hit;
            if (!intersect(primitives, geometry, nodes, ray, INFINITY, false, hit, materials, texels, textures NATIVE_ARGUMENT)) break;
            Material material = materials[hit.material];
            if (material.surface.z > .5f) {
                ray.o = offset(hit.p, hit.g, direction);
                continue;
            }
            // Emitters are sampled directly already.
            if (max3(material.emission.xyz) > 0) break;
            result = uint2(light_grid_row(grid, hit.p, hit.g),
                           as_type<uint>(cosine * lum(surface_color(material, hit, texels, textures)) / PI));
            break;
        }
    }
    results[pair] = result;
}
#endif
