// From a hit to a surface.
import table;
import frame;
import look;
import corner;
import looks.veil;

float3 mix3(float3 a, float3 b, float3 c, float2 inside) { return a + (b - a) * inside.x + (c - a) * inside.y; }
float2 mix2(float2 a, float2 b, float2 c, float2 inside) { return a + (b - a) * inside.x + (c - a) * inside.y; }

// Two numbers of 16 bits in the four bytes of a colour. A mix of colours gives the same mix of these. art.rs writes them.
float2 art_at(float4 color) { return (color.xz * 255.0 + color.yw * 65280.0) / 65535.0 - 0.5; }

// Ground that gives way is made of what lies below it.
uint material_below(Thing *thing, Hit hit) { return ((Patch *)thing.block).from[corners_of(thing, hit).x] & ((1u << SOFT_GROUND) - 1); }

Material *material_of(Frame *frame, Hit hit)
{
    Thing *thing = &frame.things[hit.thing];
    if ((thing.flags & PATCH) != 0) return (Material *)(frame.materials + uint64_t(material_below(thing, hit)) * MATERIAL_BYTES);
    return (Material *)(frame.materials + uint64_t(frame.things[hit.thing].parts[hit.part].material) * MATERIAL_BYTES);
}

// What it was painted with before its material changed, or nothing. `earlier` when that was not in this picture but in one of the last few.
Material *previous_paint(Frame *frame, Hit hit, out bool earlier)
{
    earlier = false;
    if (frame.changed == nullptr) return nullptr;
    Thing *thing = &frame.things[hit.thing];
    uint slot = (thing.flags & PATCH) != 0 ? frame.slots[material_below(thing, hit)] : thing.parts[hit.part].previous;
    if (slot == 0) return nullptr;
    earlier = (slot & EARLIER) != 0;
    return (Material *)(frame.changed + uint64_t((slot & ~EARLIER) - 1) * MATERIAL_BYTES);
}

// From the world back to where a thing was modelled.
float3 back_to(float3x4 place, float3 at)
{
    float3 a = float3(place[0].x, place[1].x, place[2].x), b = float3(place[0].y, place[1].y, place[2].y), c = float3(place[0].z, place[1].z, place[2].z);
    float3 p = cross(b, c), q = cross(c, a), r = cross(a, b);
    return float3(dot(p, at), dot(q, at), dot(r, at)) / dot(a, p);
}

// How deep and how firm ground is that gives way. On a patch its normal comes out of the squares for every pixel, so nobody sees how large the
// triangles are, and everything else is as on the ground below: the same place, the same paint and the same thing.
void give_way(Frame *frame, Thing *thing, uint3 index, float2 inside, inout Spot spot)
{
    if ((thing.flags & GIVES) != 0)
    {
        Soft *soft = &frame.softs[thing.beds];
        Give give = soft.read(soft.squares(spot.at));
        // As much of it as its points went along with: nothing on the underside of a cushion, or on a roof over the ground.
        float *takes = (float *)thing.block;
        float much = takes[index.x] + (takes[index.y] - takes[index.x]) * inside.x + (takes[index.z] - takes[index.x]) * inside.y;
        spot.gives = much > 0 && (give.packed > 0 || give.high != 0);
        spot.high = give.high * much;
        spot.packed = give.packed * much;
        spot.lean = length(give.slope) * much;
        return;
    }
    Patch *patch = (Patch *)thing.block;
    Soft *soft = patch.soft;
    Give give = soft.read(spot.local.xy / soft.cell);
    float3x3 turn = float3x3(thing.place[0].xyz, thing.place[1].xyz, thing.place[2].xyz);
    float much = takes(spot.rest_normal);
    spot.gives = much > 0 && (give.packed > 0 || give.high != 0);
    spot.high = give.high * much;
    spot.packed = give.packed * much;
    spot.lean = length(give.slope) * much;
    // From afar a pixel sees many squares, and then the points of the patch know what they are together.
    float wide = sqrt(length(spot.across) * length(spot.down)) / soft.cell;
    float3 fine = normalize(mul(turn, tilted(spot.rest_normal, give.slope * much)));
    if (dot(fine, spot.normal) > -0.5) spot.normal = normalize(lerp(fine, spot.normal, smoothstep(0.7, 2.5, wide)));
    float hand = dot(cross(spot.normal, spot.tangent), spot.bitangent) < 0 ? -1.0 : 1.0;
    float3 tangent = spot.tangent - spot.normal * dot(spot.normal, spot.tangent);
    float size = length(tangent);
    if (size > 1e-5) spot.tangent = tangent / size;
    spot.bitangent = cross(spot.normal, spot.tangent) * hand;

    Thing *ground = &((Thing *)patch.grounds)[patch.from[index.x] >> SOFT_GROUND];
    float3 stands = float3(ground.place[0].w, ground.place[1].w, ground.place[2].w);
    spot.origin = stands;
    spot.local = back_to(ground.place, spot.at - stands);
    spot.rest = back_to(ground.place, mul(thing.place, float4(spot.rest, 1)) - stands);
    spot.rest_normal = normalize(back_to(ground.place, mul(turn, spot.rest_normal)));
    spot.rest_tangent = normalize(back_to(ground.place, mul(turn, spot.rest_tangent)));
    spot.rest_bitangent = normalize(back_to(ground.place, mul(turn, spot.rest_bitangent)));
}

// `width` is how wide a pixel is where it lands, in metres.
Spot spot_of(Frame *frame, Hit hit, float3 from, float width, out float3 old)
{
    Thing *thing = &frame.things[hit.thing];
    uint3 index = corners_of(thing, hit);
    Corner ca = corner(thing, index.x), cb = corner(thing, index.y), cc = corner(thing, index.z);
    float3 a = ca.at, b = cb.at, c = cc.at;
    Spot spot;
    spot.local = mix3(a, b, c, hit.inside);
    spot.at = mul(thing.place, float4(spot.local, 1));
    spot.origin = float3(thing.place[0].w, thing.place[1].w, thing.place[2].w);
    old = mul(thing.before, float4(mix3(ca.old, cb.old, cc.old, hit.inside), 1));
    float3x3 turn = float3x3(thing.place[0].xyz, thing.place[1].xyz, thing.place[2].xyz);
    float3 e = mul(turn, b - a), f = mul(turn, c - a);
    float3 flat = cross(e, f);
    float area = length(flat);
    flat = area > 0 ? flat / area : float3(0, 0, 1);

    float3 normal = normalize(mul(turn, mix3(ca.normal, cb.normal, cc.normal, hit.inside)));
    float3 tangent = mul(turn, mix3(ca.tangent, cb.tangent, cc.tangent, hit.inside));
    tangent -= normal * dot(normal, tangent);
    float size = length(tangent);
    float3 other;
    if (size > 1e-5) tangent /= size; else across(normal, tangent, other);
    float hand = ca.hand * (determinant(turn) < 0 ? -1.0 : 1.0);

    spot.view = normalize(from - spot.at);
    if (dot(flat, normal) < 0) flat = -flat;
    // The back of a sheet looks like its front. Both normals turn towards the viewer.
    float side = dot(flat, spot.view) < 0 ? -1.0 : 1.0;
    flat *= side;
    normal *= side;
    spot.flat = flat;
    spot.normal = normal;
    spot.tangent = tangent;
    spot.bitangent = cross(normal, tangent) * hand;

    float2 ua = ca.uv, ub = cb.uv, uc = cc.uv;
    spot.uv = mix2(ua, ub, uc, hit.inside);
    spot.uv1 = mix2(ca.uv1, cb.uv1, cc.uv1, hit.inside);
    spot.color = ca.color + (cb.color - ca.color) * hit.inside.x + (cc.color - ca.color) * hit.inside.y;
    spot.rest = mix3(ca.rest, cb.rest, cc.rest, hit.inside);
    spot.rest_normal = normalize(mix3(ca.rest_normal, cb.rest_normal, cc.rest_normal, hit.inside)) * side;
    float3 rest_tangent = mix3(ca.rest_tangent, cb.rest_tangent, cc.rest_tangent, hit.inside);
    rest_tangent -= spot.rest_normal * dot(spot.rest_normal, rest_tangent);
    spot.rest_tangent = rest_tangent / max(length(rest_tangent), 1e-5);
    spot.rest_bitangent = cross(spot.rest_normal, spot.rest_tangent) * ca.rest_hand;
    spot.wrinkles = thing.wrinkles;

    // One pixel on the surface: as wide as the ray in one direction, stretched by the slant in the other.
    float slant = max(abs(dot(spot.view, flat)), 0.08);
    float3 long = spot.view - flat * dot(spot.view, flat);
    float reach = length(long);
    float3 wide;
    if (reach > 1e-4) { long /= reach; wide = cross(flat, long); } else across(flat, long, wide);
    spot.down = long * (width / slant);
    spot.across = wide * width;
    // The same two steps in uv, from the edges of the triangle.
    float2 s = ub - ua, t = uc - ua;
    float ee = dot(e, e), ef = dot(e, f), ff = dot(f, f), whole = max(ee * ff - ef * ef, 1e-20);
    float2 step = float2(dot(spot.across, e), dot(spot.across, f));
    spot.uv_across = s * ((ff * step.x - ef * step.y) / whole) + t * ((ee * step.y - ef * step.x) / whole);
    step = float2(dot(spot.down, e), dot(spot.down, f));
    spot.uv_down = s * ((ff * step.x - ef * step.y) / whole) + t * ((ee * step.y - ef * step.x) / whole);
    spot.art = art_at(spot.color);
    float2 p = art_at(ca.color), q = art_at(cb.color) - p, r = art_at(cc.color) - p;
    float2 k = cb.uv1 - ca.uv1, m = cc.uv1 - ca.uv1;
    spot.uv1_down = k * ((ff * step.x - ef * step.y) / whole) + m * ((ee * step.y - ef * step.x) / whole);
    spot.art_down = q * ((ff * step.x - ef * step.y) / whole) + r * ((ee * step.y - ef * step.x) / whole);
    step = float2(dot(spot.across, e), dot(spot.across, f));
    spot.uv1_across = k * ((ff * step.x - ef * step.y) / whole) + m * ((ee * step.y - ef * step.x) / whole);
    spot.art_across = q * ((ff * step.x - ef * step.y) / whole) + r * ((ee * step.y - ef * step.x) / whole);
    spot.seconds = frame.seconds;
    spot.outside = frame.outside;
    spot.ripples = frame.ripples;
    spot.near = true;
    spot.gives = false;
    spot.high = spot.packed = spot.lean = 0;
    if ((thing.flags & (PATCH | GIVES)) != 0) give_way(frame, thing, index, hit.inside, spot);
    return spot;
}

Veil *veil_of(Frame *frame, Hit hit) { return (Veil *)(material_of(frame, hit) + 1); }

// How a cloth that one sees through lies at a hit, for whoever looks at it from `view`. A pixel is `wide` metres there.
Lie lie_of(Frame *frame, Hit hit, float3 view, float wide)
{
    Thing *thing = &frame.things[hit.thing];
    uint3 index = corners_of(thing, hit);
    float3x3 turn = float3x3(thing.place[0].xyz, thing.place[1].xyz, thing.place[2].xyz);
    float3 a = point_of(thing, index.x), e = mul(turn, point_of(thing, index.y) - a), f = mul(turn, point_of(thing, index.z) - a);
    float2 ua = uv_of(thing, index.x), ub = uv_of(thing, index.y), uc = uv_of(thing, index.z);
    if ((thing.flags & BLOCK) == 0 && thing.uv1 != nullptr) { ua = thing.uv1[index.x]; ub = thing.uv1[index.y]; uc = thing.uv1[index.z]; }
    // Where a leg closes, one corner of a triangle may be a whole turn further than the next.
    float around = veil_of(frame, hit).around;
    if (around > 0)
    {
        ub.x -= around * round((ub.x - ua.x) / around);
        uc.x -= around * round((uc.x - ua.x) / around);
    }
    Lie it;
    it.at = mix2(ua, ub, uc, hit.inside);
    it.wide = wide;
    float3 flat = cross(e, f);
    flat /= max(length(flat), 1e-12);
    // Out of all four corners of the picture of a pixel this is the way in which it stretches over the cloth.
    float cosine = dot(flat, view);
    it.facing = abs(cosine);
    float3 one, two = view - flat * cosine;
    float size = length(two);
    if (size > 1e-4) { two /= size; one = cross(flat, two); } else across(flat, one, two);
    two /= max(it.facing, 0.12);
    float ee = dot(e, e), ef = dot(e, f), ff = dot(f, f), whole = max(ee * ff - ef * ef, 1e-20);
    float2 s = ub - ua, t = uc - ua, step = float2(dot(one, e), dot(one, f));
    it.across = s * ((ff * step.x - ef * step.y) / whole) + t * ((ee * step.y - ef * step.x) / whole);
    step = float2(dot(two, e), dot(two, f));
    it.down = s * ((ff * step.x - ef * step.y) / whole) + t * ((ee * step.y - ef * step.x) / whole);
    it.art = it.art_across = it.art_down = 0;
    if (around <= 0 && thing.colors != nullptr && veil_of(frame, hit).art.given())
    {
        float2 pa = art_at(bytes(thing.colors[index.x])), pb = art_at(bytes(thing.colors[index.y])) - pa, pc = art_at(bytes(thing.colors[index.z])) - pa;
        it.art = pa + pb * hit.inside.x + pc * hit.inside.y;
        it.art_down = pb * ((ff * step.x - ef * step.y) / whole) + pc * ((ee * step.y - ef * step.x) / whole);
        step = float2(dot(one, e), dot(one, f));
        it.art_across = pb * ((ff * step.x - ef * step.y) / whole) + pc * ((ee * step.y - ef * step.x) / whole);
    }
    it.pulled = 1.0;
    if (around > 0 && thing.colors != nullptr)
    {
        float ca = float(thing.colors[index.x] & 255), cb = float(thing.colors[index.y] & 255), cc = float(thing.colors[index.z] & 255);
        it.pulled = (ca + (cb - ca) * hit.inside.x + (cc - ca) * hit.inside.y) * (2.0 / 255.0);
    }
    return it;
}

// Whether there is anything at this place of a triangle with holes, for a ray that goes `to_unit`.
bool there(Frame *frame, Hit hit, float3 to_unit, float least)
{
    Material *material = material_of(frame, hit);
    if ((material.flags & VEIL) != 0) return veil_of(frame, hit).cover(lie_of(frame, hit, -to_unit, 0.0005)) > least;
    if (material.alpha == NONE) return true;
    Thing *thing = &frame.things[hit.thing];
    uint3 index = corners_of(thing, hit);
    float2 uv = mix2(uv_of(thing, index.x), uv_of(thing, index.y), uv_of(thing, index.z), hit.inside);
    return textures[NonUniformResourceIndex(material.alpha)].SampleLevel(samplers[WRAP], uv * material.alpha_scale, 1)[material.alpha_channel] >= least;
}

// What an eye keeps in `along` is the way its iris faces, below the cornea. See looks/eye.slang.

// A surface in 16 bytes, so that every pixel can look at its neighbours.
uint4 pack(Surface it)
{
    uint3 color = uint3(round(sqrt(saturate(it.color)) * 255.0));
    uint4 out;
    out.x = fold(it.normal);
    out.y = color.r | color.g << 8 | color.b << 16 | uint(round(saturate(it.rough) * 255.0)) << 24;
    out.z = uint(round(saturate(it.metal) * 15.0)) | uint(round(saturate(it.specular) * 63.0)) << 4 | uint(round(saturate(it.fuzz) * 63.0)) << 10 | uint(round(saturate(it.coat) * 15.0)) << 16
          | uint(round(saturate(it.occlusion) * 63.0)) << 20 | uint(round(saturate(it.through) * 15.0)) << 26 | it.model << 30;
    out.w = it.model == SKIN ? asuint(it.scatter) : fold(it.along);
    return out;
}

Surface unpack(uint4 from)
{
    Surface it;
    it.glow = 0;
    it.normal = unfold(from.x);
    it.color = pow(float3(from.y & 255, from.y >> 8 & 255, from.y >> 16 & 255) / 255.0, 2.0);
    it.rough = float(from.y >> 24) / 255.0;
    it.metal = float(from.z & 15) / 15.0;
    it.specular = float(from.z >> 4 & 63) / 63.0;
    it.fuzz = float(from.z >> 10 & 63) / 63.0;
    it.coat = float(from.z >> 16 & 15) / 15.0;
    it.occlusion = float(from.z >> 20 & 63) / 63.0;
    it.through = float(from.z >> 26 & 15) / 15.0;
    it.model = from.z >> 30;
    it.scatter = it.model == SKIN ? asfloat(from.w) : 0;
    it.along = it.model == SKIN ? float3(1, 0, 0) : unfold(from.w);
    return it;
}
