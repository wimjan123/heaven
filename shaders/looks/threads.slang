// What cloth and leather share: noise in space and threads that lie over each other. Everything is measured on the shape as it
// was modelled, so it has its real size, has no seams, and stays put when somebody moves.
import look;

float chance(int3 cell)
{
    uint h = uint(cell.x) * 1597334677u ^ uint(cell.y) * 3812015801u ^ uint(cell.z) * 2798796415u;
    h = (h ^ h >> 15) * 2246822519u;
    return float((h ^ h >> 13) >> 8) / 16777216.0;
}

float3 chances(int3 cell) { return float3(chance(cell), chance(cell + int3(131, 71, 17)), chance(cell + int3(29, 193, 87))); }

// Smooth noise from 0 to 1 with its slope in yzw.
float4 noise(float3 p)
{
    int3 i = int3(floor(p));
    float3 f = p - floor(p), u = f * f * (3.0 - 2.0 * f), du = 6.0 * f * (1.0 - f);
    float a = chance(i), b = chance(i + int3(1, 0, 0)), c = chance(i + int3(0, 1, 0)), d = chance(i + int3(1, 1, 0));
    float e = chance(i + int3(0, 0, 1)), g = chance(i + int3(1, 0, 1)), h = chance(i + int3(0, 1, 1)), j = chance(i + int3(1, 1, 1));
    float x0 = lerp(a, b, u.x), x1 = lerp(c, d, u.x), x2 = lerp(e, g, u.x), x3 = lerp(h, j, u.x);
    float y0 = lerp(x0, x1, u.y), y1 = lerp(x2, x3, u.y);
    float3 slope;
    slope.x = lerp(lerp(b - a, d - c, u.y), lerp(g - e, j - h, u.y), u.z);
    slope.y = lerp(x1 - x0, x3 - x2, u.z);
    slope.z = y1 - y0;
    return float4(lerp(y0, y1, u.z), slope * du);
}

// Three sizes of noise on top of each other. What is finer than a pixel stays out. `pixel` is in the units of p.
float4 cloud(float3 p, float pixel)
{
    float4 sum = noise(p) * float4(0.55, 0.55.xxx);
    float size = 0.5, scale = 2.03, share = 0.3;
    for (int i = 0; i < 2; i++)
    {
        float keep = 1.0 - smoothstep(0.3 * size, 1.0 * size, pixel);
        float4 more = keep > 0 ? noise(p * scale + 17.0 * (i + 1)) : float4(0.5, 0, 0, 0);
        sum += float4(lerp(0.5, more.x, keep), more.yzw * scale * keep) * share;
        size *= 0.5; scale *= 2.03; share *= 0.5;
    }
    return sum;
}

static const uint PLAIN_WEAVE = 0;
static const uint TWILL = 1;
static const uint DENIM = 2;
static const uint SATIN = 3;
static const uint KNIT = 4;

// How high the cloth is at p, in threads, and whether the lengthwise thread lies on top there.
float2 height(float2 p, uint weave)
{
    float2 f = frac(p) - 0.5;
    if (weave == KNIT)
    {
        // Two legs in every column, leaning towards each other, row after row.
        float leg = abs(abs(f.x) - 0.25) * 4.0;
        float row = frac(p.y * 1.2 - abs(f.x) * 1.1);
        return float2(saturate(1.0 - leg * leg) * (0.35 + 0.65 * sin(PI * row)), 1);
    }
    int2 cell = int2(floor(p));
    int step = weave == PLAIN_WEAVE ? 2 : weave == DENIM ? 3 : weave == SATIN ? 5 : 4;
    int at = cell.x + cell.y * (weave == SATIN ? 2 : 1);
    at = ((at % step) + step) % step;
    bool up = weave == TWILL ? at < 2 : weave == PLAIN_WEAVE ? at == 0 : at != 0;
    // The thread on top is round across and dives under at its ends.
    float2 g = up ? f : f.yx;
    float round_ = saturate(1.0 - 4.0 * g.x * g.x), dive = 1.0 - (weave == SATIN ? 0.25 : 0.55) * 4.0 * g.y * g.y;
    return float2(sqrt(round_) * dive, up ? 1.0 : 0.0);
}

struct Woven
{
    // How steep the cloth is, as a slope in the space of `rest`.
    float3 slope;
    // 1 on top of a thread and 0 in the holes between them.
    float top;
    // 1 where the lengthwise thread shows.
    float warp;
    // From 0 to 1, another number for every thread and every bit of its length.
    float yarn;
    // 1 where the slanting ribs of twill stand up, 0.5 on average. They show long after single threads are gone.
    float rib;
    // 1 when single threads are to be seen, 0 when they are finer than a pixel.
    float seen;
}

// A weave with `thread` metres from one thread to the next.
Woven woven(Spot spot, float thread, uint weave)
{
    Woven out;
    float pixel = spot.pixel() / thread;
    // Gone before a pixel holds half a thread, because that is where moire begins.
    out.seen = spot.near ? 1.0 - smoothstep(0.12, 0.42, pixel) : 0;
    out.rib = 0.5;
    out.slope = 0;
    float mean_warp = weave == DENIM ? 0.67 : weave == SATIN ? 0.8 : weave == KNIT ? 1.0 : 0.5;
    out.top = 0.6;
    out.warp = mean_warp;
    out.yarn = 0.5;
    float slanting = weave == TWILL ? 4 : weave == DENIM ? 3 : 0;
    float ribbed = spot.near && slanting > 0 ? 1.0 - smoothstep(0.15, 0.45, pixel * 1.4 / slanting) : 0;
    if (out.seen <= 0 && ribbed <= 0) return out;
    // Laid on from the two sides that look at it most, so that it stretches nowhere and no seam shows.
    float3 share = pow(abs(spot.rest_normal), 6.0);
    share *= step(0.02, share / max(share.x + share.y + share.z, 1e-6));
    share /= max(share.x + share.y + share.z, 1e-6);
    float top = 0, warp = 0, yarn = 0, rib = 0;
    for (int side = 0; side < 3; side++)
    {
        if (share[side] <= 0) continue;
        float2 p = (side == 0 ? spot.rest.yz : side == 1 ? spot.rest.xz : spot.rest.xy) / thread;
        const float e = 0.08;
        float2 h = height(p, weave);
        float2 slope = float2(height(p + float2(e, 0), weave).x - h.x, height(p + float2(0, e), weave).x - h.x) / e;
        // The edge of a thread is a step. Nothing in cloth is steeper than this.
        slope = clamp(slope, -1.6, 1.6);
        out.slope += share[side] * (side == 0 ? float3(0, slope) : side == 1 ? float3(slope.x, 0, slope.y) : float3(slope, 0));
        top += share[side] * h.x;
        warp += share[side] * h.y;
        // A yarn changes its shade slowly along its length.
        int2 cell = int2(floor(p));
        float along = (h.y > 0.5 ? p.y : p.x) / 14.0;
        int number = h.y > 0.5 ? cell.x : cell.y, bit = int(floor(along)), kind = h.y > 0.5 ? 5 : 9;
        yarn += share[side] * lerp(chance(int3(number, bit, kind)), chance(int3(number, bit + 1, kind)), smoothstep(0, 1, frac(along)));
        if (ribbed > 0) rib += share[side] * (0.5 + 0.5 * sin((p.x + p.y) * 2.0 * PI / slanting));
    }
    out.slope *= out.seen;
    out.top = lerp(out.top, top, out.seen);
    out.warp = lerp(mean_warp, warp, out.seen);
    out.yarn = lerp(0.5, yarn, out.seen);
    out.rib = lerp(0.5, rib, ribbed);
    return out;
}

// Turns a normal away from a slope in the space of `rest`.
float3 lean(Spot spot, float3 normal, float3 slope)
{
    slope -= spot.rest_normal * dot(slope, spot.rest_normal);
    return normalize(normal - spot.turn(slope));
}
