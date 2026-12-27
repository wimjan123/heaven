// Draws smoke over the settled picture. `march` goes through it for half of the pixels, up to the nearest and up to the furthest
// surface around each, and `lay_smoke` picks for every pixel what hangs before its own surface. So an edge in front of smoke stays sharp.
import table;
import frame;
import look;
import light;
import lamp;
import air;
import smoke;

struct Push
{
    Frame *frame;
    // The picture that it goes over, and its size.
    uint picture;
    uint2 size;
}
[[vk::push_constant]] Push push;

static const uint TILE = 16;
static const float BEYOND = 1e5;

float onward(float g, float cosine) { return (1 - g * g) / (4 * PI * pow(max(1 + g * g - 2 * g * cosine, 1e-4), 1.5)); }

// How much of a beam gets here.
float reaches(Smoke *smoke, Lamp lamp, uint which, float3 toward, float distance)
{
    float3 one, two;
    across(lamp.ahead, one, two);
    float ahead = dot(-toward, lamp.ahead);
    if (ahead <= 0) return 0;
    float slope = sqrt(max(1 - lamp.outer * lamp.outer, 0.0)) / max(lamp.outer, 0.05);
    float2 at = (float2(dot(-toward, one), dot(-toward, two)) / (ahead * slope) * 0.5 + 0.5) * 64 - 0.5;
    int2 first = int2(floor(at));
    float2 part = at - first;
    float sum = 0;
    for (int i = 0; i < 4; i++)
    {
        int2 side = int2(i & 1, i >> 1), pixel = clamp(first + side, 0, 63);
        float2 near = select(side == 1, part, 1 - part);
        float far = textures[smoke.reach][int2(pixel.x + int(which) * 64, pixel.y)].r;
        sum += near.x * near.y * saturate((far - distance) / 0.12 + 0.5);
    }
    return sum;
}

// The stretch of a view inside a beam.
float2 inside_beam(Lamp lamp, float3 from, float3 to_unit)
{
    float3 off = from - lamp.at;
    float c2 = lamp.outer * lamp.outer, dv = dot(to_unit, lamp.ahead), ov = dot(off, lamp.ahead);
    float a = dv * dv - c2, b = dv * ov - c2 * dot(to_unit, off), c = ov * ov - c2 * dot(off, off), root = b * b - a * c;
    // It is a cone to both sides, and only one of them is lit.
    if (root <= 0 || abs(a) < 1e-7) return a > 0 && dv > 0 ? float2(-ov / dv, BEYOND) : float2(1, 0);
    root = sqrt(root);
    float one = (-b - root) / a, two = (-b + root) / a;
    float2 span = float2(min(one, two), max(one, two));
    if (a > 0) span = dv > 0 ? float2(span.y, BEYOND) : float2(-BEYOND, span.x);
    else if (ov + dv * (span.x + span.y) * 0.5 < 0) return float2(1, 0);
    return span;
}

// What the beams of lamps add up to on a stretch, and in `before` what they add up to until `nearest`. They are narrow, so each is
// gone through by itself. `left` is the share of light that comes through the whole of `span`.
float3 beams_in(Frame *frame, Smoke *smoke, Plume *plume, float3 to_unit, float2 span, float nearest, float left, out float3 before)
{
    float3 sum = 0;
    before = 0;
    // Always as many, because a pixel with one step more than its neighbour shows as a line. A low layer is crossed in a few metres.
    int steps = (plume.flags & ROOM) != 0 && plume.half_size.z < 1 ? 10 : 24;
    for (uint n = 0; n < smoke.beam_count; n++)
    {
        Lamp lamp = frame.lamps[smoke.beams[n]];
        float2 part = inside_beam(lamp, frame.now.eye, to_unit);
        part = float2(max(part.x, span.x), min(part.y, span.y));
        // No further than the lamp reaches.
        float near = dot(lamp.at - frame.now.eye, to_unit);
        part = float2(max(part.x, near - lamp.reach), min(part.y, near + lamp.reach));
        if (part.x >= part.y) continue;
        // Steps of the same angle around the lamp (Kulla and Fajardo, 2012), so that they are as close together as the light is
        // strong. Even ones show up as rings to whoever looks into it.
        float gap = max(length(frame.now.eye + to_unit * near - lamp.at), 0.05);
        float low = atan((part.x - near) / gap), wide = atan((part.y - near) / gap) - low;
        // So thin that its steps have no length.
        if (wide <= 1e-6) continue;
        for (int i = 0; i < steps; i++)
        {
            float side = tan(low + wide * (i + 0.5) / steps), t = near + gap * side, step = gap * (1 + side * side) * wide / steps;
            float3 at = frame.now.eye + to_unit * t, toward;
            float distance;
            float3 light = shine(lamp, at, toward, distance);
            if (all(light <= 0)) continue;
            // It comes out of a lens, not out of a point.
            light *= square(distance) / (square(distance) + 0.09);
            float through = pow(max(left, 1e-4), saturate((t - span.x) / max(span.y - span.x, 1e-3))) * clear_along(frame, frame.now.eye, to_unit, t);
            light *= thick_at(smoke, plume, at) * closed(plume, t) * onward(plume.forward, dot(toward, to_unit)) * reaches(smoke, lamp, n, toward, distance) * through * step;
            sum += light;
            // The nearest surface cuts a step in two, so that nothing changes suddenly when it moves.
            before += light * saturate((nearest - t) / step + 0.5);
        }
    }
    before *= plume.beams * frame.exposure;
    return sum * (plume.beams * frame.exposure);
}

// How far the air has closed at `t` metres from the eye.
float closed(Plume *plume, float t) { return plume.near > 0 ? smoothstep(plume.near, plume.near * 2.5, t) : 1; }

[shader("compute")]
[numthreads(8, 8, 1)]
void march(uint3 id : SV_DispatchThreadID)
{
    Frame *frame = push.frame;
    Smoke *smoke = (Smoke *)frame.smoke;
    if (any(id.xy >= smoke.size)) return;
    uint2 tile = id.xy / TILE;
    uint2 mask = smoke.tiles[tile.x + tile.y * smoke.tile_count.x];
    if (all(mask == 0))
    {
        images[smoke.near_out][id.xy] = float4(0, 0, 0, 1);
        images[smoke.far_out][id.xy] = float4(0, 0, 0, 1);
        images[smoke.depth_out][id.xy] = 0;
        return;
    }
    float2 uv = (float2(id.xy) + 0.5) / smoke.size;
    float3 ray = frame.now.ray(uv);
    float longer = length(ray);
    float3 to_unit = ray / longer;
    // The surfaces around this pixel, in metres along the view.
    float nearest = BEYOND, furthest = 0;
    float2 wide = max(float2(frame.size) / smoke.size, 1.0);
    int2 first = int2(floor((uv - frame.now.jitter) * frame.size - wide)), last = int2(floor((uv - frame.now.jitter) * frame.size + wide));
    for (int y = first.y; y <= last.y; y++) for (int x = first.x; x <= last.x; x++)
    {
        float far = textures[frame.far][clamp(int2(x, y), 0, int2(frame.size) - 1)].r;
        far = far > 0 ? far : BEYOND;
        nearest = min(nearest, far);
        furthest = max(furthest, far);
    }
    float2 ends = float2(nearest, furthest) * longer;
    float4 near = float4(0, 0, 0, 1), far = float4(0, 0, 0, 1);
    for (uint word = 0; word < 2; word++) while (mask[word] != 0)
    {
        uint which = firstbitlow(mask[word]);
        mask[word] &= mask[word] - 1;
        Plume *plume = &smoke.plumes[which + word * 32];
        float2 span = stretch(plume, frame.now.eye, to_unit);
        span.y = min(span.y, ends.y);
        if (span.x >= span.y) continue;
        bool room = (plume.flags & ROOM) != 0;
        // What only lies over the ground is crossed quickly.
        int steps = !room ? 24 : plume.half_size.z < 1 ? 8 : 18;
        // Close to the eye a room asks more often, because beams are narrow there.
        float power = room ? 1.6 : 1.0;
        float3 sum = 0;
        float left = 1, before = span.x;
        float4 at_near = float4(0, 0, 0, 1);
        bool passed = span.x >= ends.x;
        for (int i = 0; i < steps; i++)
        {
            float t1 = lerp(span.x, span.y, pow(float(i + 1) / steps, power));
            // The nearest surface cuts a step in two, so that nothing changes suddenly when it moves.
            float step = t1 - before, t = before + step * 0.5;
            float3 at = frame.now.eye + to_unit * t;
            float thick = thick_at(smoke, plume, at) * closed(plume, t);
            float cut = saturate((ends.x - before) / step);
            float3 lit = 0;
            if (thick > 1e-4)
            {
                float3 cell = clamp((at - plume.light_low) / plume.light_size * plume.light_cells, 0.5, plume.light_cells - 0.5) + plume.light_at;
                float3 place = cell / float3(256, 192, 24);
                float3 light = volumes[smoke.light].SampleLevel(samplers[CLAMP], place, 0).rgb;
                float3 way = volumes[smoke.way].SampleLevel(samplers[CLAMP], place, 0).xyz / max(luminance(light), 1e-6);
                lit = light * (plume.lamps * max(1 + 3 * plume.forward * dot(way, to_unit), 0.12) / (4 * PI));
            }
            float lost = exp(-thick * step);
            // The haze before this step, as over everything else. One distance for all of a deep room would make it darker the deeper it is.
            float clear = clear_along(frame, frame.now.eye, to_unit, t);
            lit = lit * plume.color * clear + frame.fog_color * ((1 - clear) * frame.exposure);
            if (!passed)
            {
                float some = exp(-thick * step * cut);
                at_near = float4(sum + lit * (left * (1 - some)), left * some);
                passed = cut < 1;
            }
            sum += lit * (left * (1 - lost));
            left *= lost;
            before = t1;
            if (left < 0.004) { if (!passed) at_near = float4(sum, left); break; }
        }
        if (smoke.beam_count > 0)
        {
            float3 before_edge;
            sum += beams_in(frame, smoke, plume, to_unit, span, ends.x, left, before_edge) * plume.color;
            at_near.rgb += before_edge * plume.color;
        }
        near.rgb += near.a * at_near.rgb;
        near.a *= at_near.a;
        far.rgb += far.a * sum;
        far.a *= left;
        if (far.a < 0.004) break;
    }
    images[smoke.near_out][id.xy] = near;
    images[smoke.far_out][id.xy] = far;
    images[smoke.depth_out][id.xy] = float4(ends, 0, 0);
}

[shader("compute")]
[numthreads(8, 8, 1)]
void lay_smoke(uint3 id : SV_DispatchThreadID)
{
    Frame *frame = push.frame;
    Smoke *smoke = (Smoke *)frame.smoke;
    if (any(id.xy >= push.size)) return;
    float2 uv = (float2(id.xy) + 0.5) / push.size;
    float2 half_at = uv * smoke.size - 0.5;
    int2 most = int2(smoke.size) - 1, first = int2(floor(half_at));
    float2 part = half_at - first;
    bool none = true;
    for (int i = 0; i < 4; i++)
    {
        uint2 tile = uint2(clamp(first + int2(i & 1, i >> 1), 0, most)) / TILE;
        none = none && all(smoke.tiles[tile.x + tile.y * smoke.tile_count.x] == 0);
    }
    if (none) return;
    float longer = length(frame.now.ray(uv));
    // How far this pixel looks. The small picture looked a little beside it, so between its pixels there is part of each.
    float2 small_at = (uv - frame.now.jitter) * frame.size - 0.5;
    int2 small_first = int2(floor(small_at)), small_most = int2(frame.size) - 1;
    float2 small_part = small_at - small_first;
    float4 fars, shares;
    for (int i = 0; i < 4; i++)
    {
        int2 side = int2(i & 1, i >> 1);
        float far = textures[frame.far][clamp(small_first + side, 0, small_most)].r;
        fars[i] = (far > 0 ? far : BEYOND) * longer;
        float2 near = select(side == 1, small_part, 1 - small_part);
        shares[i] = near.x * near.y;
    }
    float4 sum = 0;
    float all_shares = 0;
    for (int i = 0; i < 4; i++)
    {
        int2 side = int2(i & 1, i >> 1), pixel = clamp(first + side, 0, most);
        float2 share = select(side == 1, part, 1 - part);
        float2 ends = textures[smoke.depth][pixel].xy;
        float4 near = textures[smoke.near][pixel], far = textures[smoke.far][pixel];
        // Between its nearest and its furthest surface it is part of the way.
        float4 t = saturate((fars - ends.x) / max(ends.y - ends.x, 0.02));
        // A flat floor lies evenly between the two, but most edges have nothing there.
        float weight = share.x * share.y;
        sum += lerp(near, far, dot(t, shares)) * weight;
        all_shares += weight;
    }
    sum /= all_shares;
    float3 old = images[push.picture][id.xy].rgb;
    images[push.picture][id.xy] = float4(old * sum.a + sum.rgb, 1);
}
