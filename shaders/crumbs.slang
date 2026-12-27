// What ground is made of, close by: grains, crumbs and lumps that are finer than any triangle. All of it lies in the world in three directions,
// so it neither stretches down the wall of a print nor moves when somebody looks from elsewhere.
import look;

// Three numbers for a place in a lattice, each from 0 to 1.
float3 scattered(int3 at)
{
    uint3 v = uint3(at) * uint3(1664525u, 1013904223u, 0x9e3779b9u) + uint3(1013904223u, 0x85ebca6bu, 1664525u);
    v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
    v ^= v >> 16;
    v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
    return float3(v >> 8) / 16777216.0;
}

// How much of something so many metres across is still seen when a pixel covers so many.
float seen_of(float size, float pixel) { return 1 - smoothstep(0.22, 0.8, pixel / size); }

// A pixel on the ground, as wide as it is on the whole. Its long side would blur everything that is seen at a slant.
float pixel_of(Spot spot) { return sqrt(length(spot.across) * length(spot.down)); }

// Round lumps that lie against each other.
struct Lump
{
    // Out of the middle of the one that is on top here, and shorter than one near its own middle.
    float3 way;
    // How far it stands out, from 0 in a crack to 1.
    float high;
    // Its own number, from 0 to 1.
    float own;

    static Lump at(float3 place)
    {
        float3 base = floor(place - 0.5);
        Lump best = { float3(0), 0, 0 };
        float most = -1e9;
        for (int i = 0; i < 8; i++)
        {
            float3 cell = base + float3(i & 1, i >> 1 & 1, i >> 2);
            float3 dice = scattered(int3(cell));
            float3 off = place - (cell + 0.5 + (dice - 0.5) * 0.62);
            float radius = 0.52 + 0.34 * frac(dice.x * 7.31 + dice.y * 3.17);
            float deep = radius * radius - dot(off, off);
            if (deep > most)
            {
                most = deep;
                best = { off / radius, saturate(deep / (radius * radius)), frac(dice.z * 5.17 + dice.x) };
            }
        }
        return best;
    }
}

// Soft bumps: from -1 to 1, and how steep they are along each direction.
float4 bumps(float3 place)
{
    float3 low = floor(place), t = place - low;
    float3 s = t * t * (3 - 2 * t), d = 6 * t * (1 - t);
    float c[8];
    for (int i = 0; i < 8; i++) c[i] = scattered(int3(low) + int3(i & 1, i >> 1 & 1, i >> 2)).x;
    float a = lerp(c[0], c[1], s.x), b = lerp(c[2], c[3], s.x), e = lerp(c[4], c[5], s.x), f = lerp(c[6], c[7], s.x);
    float g = lerp(a, b, s.y), h = lerp(e, f, s.y);
    float x = lerp(lerp(c[1] - c[0], c[3] - c[2], s.y), lerp(c[5] - c[4], c[7] - c[6], s.y), s.z) * d.x;
    float y = lerp(b - a, f - e, s.z) * d.y;
    return float4(lerp(g, h, s.z) * 2 - 1, float3(x, y, (h - g) * d.z) * 2);
}

// The same, turned so that its lattice lies along nothing that people build or look along.
float4 swells(float3 place)
{
    static const float3x3 turned = float3x3(0.36, 0.48, -0.8, -0.8, 0.6, 0.0, 0.48, 0.64, 0.6);
    float4 it = bumps(mul(turned, place));
    return float4(it.x, mul(it.yzw, turned));
}

// Broken stuff: bulges of every size with sharp cracks between them. How high from 0 to 1, and how steep.
float4 broken(float3 place, float pixel, float size)
{
    float4 sum = 0;
    float part = 0.55, times = 1;
    // Nothing breaks in straight rows.
    float4 bent = swells(place * 0.45 + 9.1);
    place += bent.yzw * 0.35;
    for (int i = 0; i < 3; i++)
    {
        float seen = seen_of(size / times, pixel);
        if (seen <= 0) break;
        float4 it = swells(place * times + i * 5.3);
        float side = it.x < 0 ? -1 : 1, high = abs(it.x);
        // Round on top, and nearly shut at the bottom.
        sum += float4(sqrt(high + 0.02), it.yzw * (side * 0.5 / sqrt(high + 0.02)) * times) * (part * seen);
        part *= 0.52;
        times *= 2.13;
    }
    return sum;
}

// Crumbs of three sizes that lie loose on finer ground, `many` of them from 0 to 1. Turns `normal`, and says how much light gets in between and
// how much lighter or darker each is.
float2 crumbled(inout float3 normal, float3 place, float size, float pixel, float many)
{
    float open = 1, tint = 0;
    for (int i = 0; i < 3; i++)
    {
        float seen = seen_of(size, pixel);
        if (seen <= 0) continue;
        float3 at = place / size + i * 17.7;
        // Out of round, or they would be pebbles.
        at += swells(at * 1.3).yzw * 0.10;
        Lump lump = Lump.at(at);
        // Only some of them stand out of the rest. Large ones are rare.
        float here = seen * smoothstep(0.06, 0.2, many * (0.34 + 0.16 * i) - lump.own + 0.06) * smoothstep(0.04, 0.3, lump.high);
        normal = rounded(normal, lump.way, 0.62 * here);
        open *= 1 - seen * 0.35 * many * (1 - smoothstep(0, 0.22, lump.high));
        tint += (frac(lump.own * 37.0) - 0.5) * 0.3 * here;
        size *= 0.43;
    }
    return float2(open, tint);
}

// Leans a normal with a height that has this slope in space, in metres for each metre.
float3 leant(float3 normal, float3 slope) { return normalize(normal - (slope - normal * dot(normal, slope))); }

// Turns a normal towards the way out of a lump.
float3 rounded(float3 normal, float3 way, float much) { return normalize(lerp(normal, normal * 0.35 + way, much)); }
