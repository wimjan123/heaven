// Words and signs over the finished picture, at full resolution. Colours are the ones of the screen, because the finish is over.
import stroke;

[shader("vertex")]
Corner vertex(uint corner : SV_VertexID, uint mark : SV_InstanceID) { return corner_of(corner, mark); }

// How far a point is from the edge of a coffin in pixels, and negative inside. Its head is at y 0 and its middle at x 0.
float coffin(float2 at, float2 size)
{
    // A long word lies down in it, with its head on the left.
    if (size.x > size.y)
    {
        at = float2(at.y - size.y / 2, at.x + size.x / 2);
        size = size.yx;
    }
    float slim = size.x / 2, shoulder = 0.27 * size.y;
    float2 corners[6] = { float2(-0.58 * slim, 0), float2(0.58 * slim, 0), float2(slim, shoulder), float2(0.54 * slim, size.y), float2(-0.54 * slim, size.y), float2(-slim, shoulder) };
    float near = 1e9, side = 1;
    for (uint i = 0, j = 5; i < 6; j = i++)
    {
        float2 edge = corners[j] - corners[i], to = at - corners[i];
        float2 away = to - edge * saturate(dot(to, edge) / dot(edge, edge));
        near = min(near, dot(away, away));
        bool3 above = bool3(at.y >= corners[i].y, at.y < corners[j].y, edge.x * to.y > edge.y * to.x);
        if (all(above) || !any(above)) side = -side;
    }
    return side * sqrt(near);
}

// How far a point is from the line of a cross, a circle, a square or a triangle with this radius around the middle.
float sign_line(uint which, float2 at, float radius)
{
    float2 away = abs(at);
    if (which == 0) return max(abs(away.x - away.y) * 0.7071, max(away.x, away.y) - 0.86 * radius);
    if (which == 1) return abs(length(at) - radius);
    if (which == 2) return abs(max(away.x, away.y) - 0.84 * radius);
    // Its middle lies a little lower, so that it looks as large as the others.
    at.y -= 0.14 * radius;
    return abs(max(0.866 * abs(at.x) - 0.5 * at.y, at.y) - 0.56 * radius);
}

float cover(Mark *it, float2 here)
{
    float2 size = it.high - it.low, place = here / size;
    switch (it.kind)
    {
    case LETTER: return textures[NonUniformResourceIndex(it.picture)].SampleLevel(samplers[CLAMP], lerp(it.from, it.to, place), 0).r;
    case PLAIN:
    case PHOTO: return 1;
    case SHADE:
    {
        // It fades out before every edge, over about.x pixels.
        float2 rise = smoothstep(0, 1, min(here, size - here) / max(min(it.about.x, size / 2), 1e-3));
        return rise.x * rise.y;
    }
    case FADE:
    {
        // From left to right through four shares.
        float at = min(place.x * 3, 2.999);
        return lerp(it.about[uint(at)], it.about[uint(at) + 1], frac(at));
    }
    case SIGN:
    {
        float line = max(1.0, 0.13 * size.y);
        return saturate(0.5 + line / 2 - sign_line(uint(it.about.x), here - size / 2, size.y / 2 - line));
    }
    }
    // Around a coffin is room for its shadow, about.x pixels. It is empty above about.y of its height.
    float room = it.about.x;
    float2 inner = size - 2 * room;
    if (here.y < room + it.about.y * inner.y) return 0;
    float away = coffin(float2(here.x - size.x / 2, here.y - room), inner);
    if (it.kind == BODY) return saturate(0.5 - away);
    if (it.kind == SHADOW) return square(saturate(1 - away / (0.9 * room)));
    return saturate(min(0.5 - away, away + max(1.25, 0.05 * inner.y) + 0.5));
}

// Oklab, by Björn Ottosson.
float3 to_oklab(float3 light)
{
    float3 cones = float3(
        dot(light, float3(0.4122214708, 0.5363325363, 0.0514459929)),
        dot(light, float3(0.2119034982, 0.6806995451, 0.1073969566)),
        dot(light, float3(0.0883024619, 0.2817188376, 0.6299787005)));
    cones = pow(max(cones, 0), 1.0 / 3.0);
    return float3(
        dot(cones, float3(0.2104542553, 0.7936177850, -0.0040720468)),
        dot(cones, float3(1.9779984951, -2.4285922050, 0.4505937099)),
        dot(cones, float3(0.0259040371, 0.7827717662, -0.8086757660)));
}

float3 from_oklab(float3 lab)
{
    float3 cones = float3(
        lab.x + 0.3963377774 * lab.y + 0.2158037573 * lab.z,
        lab.x - 0.1055613458 * lab.y - 0.0638541728 * lab.z,
        lab.x - 0.0894841775 * lab.y - 1.2914855480 * lab.z);
    cones = cones * cones * cones;
    return float3(
        dot(cones, float3(4.0767416621, -3.3077115913, 0.2309699292)),
        dot(cones, float3(-1.2684380046, 2.6097574011, -0.3413193965)),
        dot(cones, float3(-0.0041960863, -0.7034186147, 1.7076147010)));
}

static const uint MIX_LIGHT = 1;
static const uint MIX_OKLAB = 2;

float3 to_mix(uint mix, float3 screen) { return mix == MIX_LIGHT ? light_of(screen) : mix == MIX_OKLAB ? to_oklab(light_of(screen)) : screen; }

float4 gradient(Mark *it, float2 here)
{
    float2 size = it.high - it.low, along = float2(sin(it.angle), -cos(it.angle));
    float at = dot(here - size / 2, along) / max(dot(size, abs(along)), 1e-6) + 0.5;
    Stop *stops = &push.stops[it.first];
    uint next = 0;
    while (next < it.count && stops[next].at <= at) next++;
    if (next == 0) return stops[0].ink;
    if (next == it.count) return stops[it.count - 1].ink;
    Stop from = stops[next - 1], to = stops[next];
    float share = saturate((at - from.at) / max(to.at - from.at, 1e-6));
    float3 mixed = lerp(to_mix(it.mix, from.ink.rgb), to_mix(it.mix, to.ink.rgb), share);
    if (it.mix == MIX_LIGHT) mixed = screen_of(mixed);
    if (it.mix == MIX_OKLAB) mixed = screen_of(from_oklab(mixed));
    return float4(saturate(mixed), lerp(from.ink.a, to.ink.a, share));
}

float4 fill_of(Mark *it, float2 here)
{
    if (it.kind == GRADIENT)
    {
        float4 ink = gradient(it, here);
        return over(ink.rgb, ink.a);
    }
    if (it.kind == IMAGE)
    {
        float2 part = lerp(it.from, it.to, here / (it.high - it.low));
        float4 read = textures[NonUniformResourceIndex(it.picture)].Sample(samplers[CLAMP_SHARP], part);
        if (read.a <= 0) return 0;
        return over_light(read.rgb / read.a * light_of(it.ink.rgb), read.a * it.ink.a);
    }
    return over(it.ink.rgb, it.ink.a);
}

[shader("fragment")]
float4 fragment(Corner corner) : SV_Target
{
    Mark *it = mark_of(corner);
    float2 here = corner.here, size = it.high - it.low;
    float clip = clipped(corner);
    if (it.kind < CARD)
    {
        float share = it.share * it.ink.a * clip * cover(it, here);
        if (it.kind == PHOTO) return over(textures[NonUniformResourceIndex(it.picture)].SampleLevel(samplers[CLAMP], here / size, 0).rgb, share);
        return over(it.ink.rgb, share);
    }

    // Fill and border share one outer edge. Composite them before applying group opacity,
    // so the antialiased edge never shows a fringe or becomes more opaque than its group.
    float4 back = inverse_turn(it.turn);
    float edge = coverage(here, size, it.about, back);
    float outer = min(clip, edge);
    float4 fill = fill_of(it, here);
    float4 result = outer * fill;
    if (it.wide > 0)
    {
        float2 rest = size - 2 * it.wide;
        float inner = all(rest > 0) ? coverage(here - it.wide, rest, max(it.about - it.wide, 0), back) : 0;
        // A clip reduces the coverage of both colours in the same proportion.
        float ring = outer * saturate(1 - inner / max(edge, 1e-6));
        result += ring * it.border.a * (over(it.border.rgb, 1) - fill);
    }
    return it.share * result;
}
