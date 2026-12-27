// Snow in the air as somebody sees it who stands in it. A flake is a small tuft and never a pin: it draws a short bent smear while the
// shutter is open, it is a wide soft disc when it is out of focus, and it is only as bright as the lamps that see it make it. The field
// repeats around the eye and is fixed to the ground, so walking goes through it. Rays ask for open sky and for the lamps.
import table;
import frame;
import look;
import corner;
import light;
import trace;
import lamp;
import air;

static const uint PEOPLE = 6;

// heaven-render/src/flakes.rs holds the same.
struct Flakes
{
    // Metres a second, the wind of this moment included, and the same for the eye.
    float3 fall;
    float shutter;
    float3 eye;
    // How far the wind throws a flake about, in metres.
    float swirl;
    // How far all of them went through the box so far.
    float3 went;
    // How much they come in clouds, from 0 to 1.
    float gusts;
    // Metres across, the smallest and the largest.
    float2 wide;
    float focus;
    // The disc of something infinitely far, as a share of the width of the picture.
    float blur;
    float3 color;
    float longest;
    // The middle of the box that the field repeats in, and its size.
    float3 middle;
    // How thick it is at this moment, from 0 in a lull to 1 in the hardest gust.
    float thick;
    float3 box;
    uint salt;
    // Whom the wind goes around: the middle, the foot, and how wide. No width is nobody.
    float4 people[PEOPLE];
}

struct Push
{
    Frame *frame;
    Flakes *flakes;
    float2 size;
    uint count;
}
[[vk::push_constant]] Push push;

static const float CLOSEST = 0.3;
static const uint EACH = 32;

struct Between
{
    float4 position : SV_Position;
    // Across and along, in halves of its width.
    float2 inside;
    nointerpolation float3 light;
    nointerpolation float share;
    // Half of its length and how far it bends, in halves of its width.
    nointerpolation float2 smear;
    // 0 is a tuft and 1 is a disc of the lens.
    nointerpolation float soft;
    nointerpolation float far;
}

struct Face { bool gone : SV_CullPrimitive; }

float3 chance(uint which, uint salt)
{
    Dice dice = Dice.roll(uint2(which, salt), 0, 22);
    return float3(dice.pair(), dice.next());
}

float2 around(float2 at, float4 one)
{
    float2 off = at - one.xy;
    return one.xy + off * sqrt(1 + square(one.w) / max(dot(off, off), 1e-3));
}

// Where a flake is that the even wind alone would have brought to `at`.
float3 whirled(Flakes *flakes, float3 at, float seconds, float own)
{
    float3 q = at * 1.15 + float3(0, 0, seconds * 0.9), r = at.zxy * 3.1 + seconds * 2.3 + own * 4;
    float3 off = float3(sin(q.y + 1.7 * sin(q.z * 1.3)), sin(q.z + 1.7 * sin(q.x * 1.1)), 0.6 * sin(q.x + 1.7 * sin(q.y * 1.2)));
    off += 0.38 * float3(sin(r.x + sin(r.y)), sin(r.y + sin(r.z)), sin(r.z + sin(r.x)));
    float more = 1;
    for (uint i = 0; i < PEOPLE; i++)
    {
        float4 one = flakes.people[i];
        if (one.w <= 0 || at.z < one.z - 0.2 || at.z > one.z + 2.3) continue;
        // The air behind somebody turns more than the air before him.
        float2 off_him = at.xy - one.xy - normalize(flakes.fall.xy + 1e-5) * 0.5;
        more += 1.4 * exp(-dot(off_him, off_him) / 0.7);
    }
    at += off * (flakes.swirl * more);
    for (uint i = 0; i < PEOPLE; i++)
    {
        float4 one = flakes.people[i];
        if (one.w > 0 && at.z > one.z - 0.2 && at.z < one.z + 2.0) at.xy = around(at.xy, one);
    }
    return at;
}

bool open(Frame *frame, float3 at, float3 fall)
{
    // A storm blows nearly level, but its snow comes over a wall and round a corner all the same. Only a roof keeps it out.
    Dice dice = { 1 };
    return !blocked(frame, at, normalize(float3(-fall.xy * 0.04, 1)), 40.0, SEEN | SHADOWS | ROOFS, dice);
}

// Ice sends light to all sides, and most of it on in nearly the way that it came.
float3 lit(Frame *frame, float3 at, float3 view, inout Dice dice)
{
    // The whole sky lights it, and what comes off the snow below does as well.
    float3 sum = sky_along(frame, float3(0, 0, 1), 1.5) * (PI * 0.8);
    LampsHere here = LampsHere.of(frame, at);
    float best = 0;
    for (uint n = 0; n < here.count; n++)
    {
        float3 to_unit;
        float distance;
        Lamp lamp = frame.lamps[here.lamp(n)];
        best = max(best, luminance(shine(lamp, at, to_unit, distance)));
    }
    for (uint n = 0; n < here.count; n++)
    {
        Lamp lamp = frame.lamps[here.lamp(n)];
        // A lamp for people alone lights what flies before them as well, or it would be dark on a bright face.
        float3 to_unit;
        float distance;
        float3 light = shine(lamp, at, to_unit, distance);
        // What hardly counts is not worth a ray, and without one it may not count.
        if (luminance(light) < best * 0.3 || all(light <= 0)) continue;
        if (blocked(frame, at, to_unit, distance - max(lamp.housing, 0.05), SHADOWS, dice)) continue;
        // A lamp is no point, so nothing right beside it burns out.
        if (lamp.kind != SUN) light *= square(distance) / (square(distance) + 0.06);
        float on = saturate(dot(view, to_unit) * 0.5 + 0.5);
        sum += light * (0.15 + 0.55 * pow(on, 7.0));
    }
    return sum;
}

float4 onto(Frame *frame, float3 at)
{
    View now = frame.now;
    now.jitter = 0;
    return now.clip(at);
}

[shader("mesh")]
[numthreads(EACH, 1, 1)]
[outputtopology("triangle")]
void flakes(uint3 group : SV_GroupID, uint index : SV_GroupIndex, OutputVertices<Between, 128> points, OutputPrimitives<Face, 64> faces, OutputIndices<uint3, 64> corners)
{
    SetMeshOutputCounts(128, 64);
    Frame *frame = push.frame;
    Flakes *all = push.flakes;
    uint which = group.x * EACH + index, first = index * 4;
    float3 BOX = all.box;
    float3 h = chance(which, 1 + all.salt), k = chance(which, 2 + all.salt), eye = frame.now.eye;
    // Its own pace, so that no two keep together. In whole hundredths, because `went` begins again after a hundred boxes.
    float pace = floor(86 + k.y * 20.99) / 100;
    float3 at = h * BOX + all.went * pace;
    float3 low = all.middle - BOX * 0.5;
    at = low + BOX * frac((at - low) / BOX);
    float3 edge = 1 - abs(at - low - BOX * 0.5) / (BOX * 0.5);
    // Curtains of snow go by with the wind, wide ones and torn ones in them. Whole waves fit in a hundred boxes.
    float3 c = (at - all.went * 0.9) * (2 * PI * 10 * max(round(BOX * float3(0.788, 0.788, 1.146)), 1) / (BOX * 90));
    float wide_ = 0.5 + 0.5 * sin(c.x + 1.9 * sin(c.y * 0.7) + 0.8 * sin(c.z)) * sin(c.y * 1.1 + 1.6 * sin(c.x * 0.6));
    float torn = 0.5 + 0.5 * sin(c.x * 3.1 + 2.1 * sin(c.y * 2.3 + c.z)) * sin(c.y * 2.7 + 1.7 * sin(c.x * 1.9));
    float cloud = (wide_ * 0.62 + torn * 0.38) * lerp(1.0, 0.5 + 1.6 * all.thick, all.gusts);
    float share = smoothstep(0.0, 0.2, min(edge.x, min(edge.y, edge.z))) * smoothstep(k.x * all.gusts - 0.12, k.x * all.gusts + 0.12, cloud);
    // Whatever is behind the eye or in a gap between curtains costs nothing more.
    float3 off = at - eye;
    float2 half_view = float2(length(frame.now.right), length(frame.now.up));
    float2 beside = abs(float2(dot(off, frame.now.right), dot(off, frame.now.up))) / half_view - max(dot(off, frame.now.ahead), 0) * half_view * 1.15;
    // Nor does what is so far beside the picture that no whirl brings it in, or what covers next to nothing of a pixel: the haze shows that.
    float2 h2 = chance(which, 3 + all.salt).xy;
    float is = lerp(all.wide.x, all.wide.y, pow(h2.x, 5.0)), of_pixel = 2 * half_view.x / push.size.x, loose = 0.3 + all.swirl * 4;
    if (which >= push.count || share < 0.01 || dot(off, frame.now.ahead) < -loose || any(beside > loose) || is < 0.3 * of_pixel * (dot(off, frame.now.ahead) - loose)) share = 0;
    float3 fall = all.fall * pace;
    float3 now = at, before = at;
    if (share > 0)
    {
        now = whirled(all, at, frame.seconds, k.z);
        before = whirled(all, at - fall * all.shutter, frame.seconds - all.shutter, k.z) + all.eye * all.shutter;
    }
    float3 there = now - eye;
    float far = length(there), depth = dot(there, frame.now.ahead);
    float2 side = abs(float2(dot(there, frame.now.right) / dot(frame.now.right, frame.now.right), dot(there, frame.now.up) / dot(frame.now.up, frame.now.up))) / max(depth, 0.01);
    // Few pass right before the eyes, and those are large pale smudges and not lines over a face.
    float close = 1 - smoothstep(0.7, 2.2, depth);
    share *= smoothstep(CLOSEST, CLOSEST * 2, depth) * (chance(which, 5 + all.salt).x < close * 0.8 ? 0 : 1) * lerp(1.0, 0.55, close);
    float pixel = depth * of_pixel;
    bool gone = depth < CLOSEST || share < 0.01 || any(side > 1.15) || is < 0.3 * pixel || !open(frame, now, all.fall);
    Between four[4];
    for (int i = 0; i < 4; i++) four[i] = { float4(0), float2(0), float3(0), 0, float2(0), 0, 0 };
    if (!gone)
    {
        float3 smear = (before - now) * lerp(1.0, 0.55, close);
        // One tumbles past flat and another edge on, so no two smears are as long.
        float long = length(smear), kept = min(long, all.longest) * lerp(0.12, 1.0, square(chance(which, 4 + all.salt).x));
        smear *= kept / max(long, 1e-6);
        // What it is made wider than it is, by a pixel or by the lens, it loses in cover.
        // The disc of the lens, in metres at the depth of the flake.
        float disc = all.blur * abs(1 - all.focus / depth) * depth * 2 * length(frame.now.right);
        float wide = sqrt(square(max(is, 1.1 * pixel)) + square(disc) + square(0.006 * close));
        float cover = is * (kept + is) / (wide * (kept + wide));
        Dice dice = Dice.roll(uint2(which, frame.number), 0, 24);
        float3 middle = now + smear * 0.5, view = there / far;
        float3 across = cross(smear, view);
        float reach = length(across);
        across = reach > 1e-5 ? across / reach : normalize(frame.now.right);
        float3 along = cross(view, across);
        float half = wide * 0.5, seen = abs(dot(smear, along)) * 0.5, bend = (h2.y - 0.5) * abs(h2.y - 0.5) * 0.25 * seen / half;
        float2 most = float2(1 + abs(bend), seen / half + 1);
        float3 light = lit(frame, now, view, dice) * all.color / PI;
        for (int i = 0; i < 4; i++)
        {
            float2 corner = float2((i & 1) != 0 ? 1 : -1, (i & 2) != 0 ? 1 : -1) * most;
            four[i].position = onto(frame, middle + (across * corner.x + along * corner.y) * half);
            four[i].inside = corner;
            four[i].light = light;
            four[i].share = saturate(cover * share);
            four[i].smear = float2(seen / half, bend);
            four[i].soft = saturate(disc / wide);
            four[i].far = depth;
        }
    }
    for (int i = 0; i < 4; i++) points[first + i] = four[i];
    corners[index * 2] = first + uint3(0, 1, 2);
    corners[index * 2 + 1] = first + uint3(2, 1, 3);
    faces[index * 2] = { gone };
    faces[index * 2 + 1] = { gone };
}

[shader("fragment")]
float4 fragment(Between in) : SV_Target
{
    Frame *frame = push.frame;
    // The picture that says how far everything is, is smaller and looked a little beside this one, so an edge covers part of a flake.
    float2 small_at = (in.position.xy / push.size - frame.now.jitter) * frame.size - 0.5, part = frac(small_at);
    float seen = 0;
    for (int i = 0; i < 4; i++)
    {
        int2 side = int2(i & 1, i >> 1);
        float behind = textures[frame.far][clamp(int2(floor(small_at)) + side, 0, int2(frame.size) - 1)].r;
        float2 near = select(side == 1, part, 1 - part);
        if (!(behind > 0 && behind < in.far)) seen += near.x * near.y;
    }
    if (seen <= 0) discard;
    float long = in.smear.x, on = clamp(in.inside.y, -long, long);
    float beside = in.smear.y * (1 - square(on / max(long, 1e-3)));
    float off = length(float2(in.inside.x - beside, in.inside.y - on));
    float there = seen * in.share * smoothstep(1.0, lerp(0.1, 0.72, in.soft), off);
    // A smear is thickest where it was longest, and thin at one end.
    there *= lerp(1.0, (1 - 0.6 * square(on / max(long, 1e-3))) * (0.75 + 0.25 * on / max(long, 1e-3)), saturate(long * 0.5));
    float clear = clear_along(frame, frame.now.eye, frame.now.ahead, in.far);
    return float4((in.light * clear + frame.fog_color * (1 - clear)) * (there * frame.exposure), there);
}
