// Rain as somebody sees it who stands in it: streaks that catch the lamps, and drops that burst where they land. It is always the
// same field around the eye, fixed to the ground, so walking goes through it. One ray for each streak asks for open sky.
import table;
import frame;
import look;
import corner;
import light;
import trace;
import lamp;
import air;

struct Push
{
    Frame *frame;
    // How far it falls in a second, and how far the wind takes it meanwhile.
    float3 fall;
    // Streaks in a cubic metre, and drops that land on a square metre in a second.
    float many;
    float landing;
    // The size of the picture that it is drawn over.
    float2 size;
    uint count;
    // Only for dust.
    Dust *dust;
    // How far all streaks went through the box so far.
    float3 went;
}
[[vk::push_constant]] Push push;

// Specks that hang in the air of a room, seen where a lamp shines on them. heaven-render/src/frame.rs has the same.
struct Dust
{
    float3 middle;
    // Radians around Z.
    float yaw;
    float3 half_size;
    // How far across a speck is, in metres.
    float size;
    // Metres that it sank and went by itself.
    float3 drift;
    float bright;
    float3 color;
    uint salt;
}

// A drop right before the eye would be a thick white bar.
static const float CLOSEST = 0.8;
static const float3 BOX = float3(40, 40, 18);
// Splashes are only seen close by.
static const float2 FLOOR = float2(16, 16);
static const float LIFE = 0.16;

struct Between
{
    float4 position : SV_Position;
    float3 light;
    // Across from -1 to 1, along from 0 to 1.
    float2 inside;
    float far;
}

struct Face { bool gone : SV_CullPrimitive; }

float3 chance(uint which, uint salt)
{
    Dice dice = Dice.roll(uint2(which, salt), 0, 21);
    return float3(dice.pair(), dice.next());
}

// Water throws light on in nearly the way it came, and a little to all sides.
float3 lit(Frame *frame, float3 at, float3 view)
{
    float3 sum = sky_along(frame, float3(0, 0, 1), 1.5) * 0.35;
    LampsHere here = LampsHere.of(frame, at);
    for (uint n = 0; n < here.count; n++)
    {
        Lamp lamp = frame.lamps[here.lamp(n)];
        if (lamp.people_only != 0) continue;
        float3 to_unit;
        float distance = 0;
        float3 light = shine(lamp, at, to_unit, distance);
        float ahead = saturate(dot(view, to_unit) * 0.5 + 0.5);
        sum += light * (0.05 + 0.9 * pow(ahead, 12.0));
    }
    return sum;
}

bool open(Frame *frame, float3 at)
{
    Dice dice = { 1 };
    // Water does not ask whether something throws a shadow, only whether it is there.
    return !blocked(frame, at, -normalize(push.fall), 60.0, SEEN | SHADOWS | ROOFS, dice);
}

float4 onto(Frame *frame, float3 at)
{
    View now = frame.now;
    now.jitter = 0;
    return now.clip(at);
}

// A quad between two points that is `wide` metres and never thinner than a pixel. What it is made wider, it loses in light.
void quad(Frame *frame, float3 a, float3 b, float wide, float3 light, uint first, inout Between points[4])
{
    float3 there = (a + b) * 0.5 - frame.now.eye;
    float far = max(dot(there, frame.now.ahead), 0.01);
    float pixel = far * 2 * length(frame.now.right) / push.size.x;
    float half = max(wide, pixel) * 0.5;
    light *= wide / (half * 2);
    // Nothing is left to see of a streak that points straight at the eye.
    float3 side = cross(b - a, there);
    side *= half / max(length(side), 1e-6);
    for (int i = 0; i < 4; i++)
    {
        points[i].position = onto(frame, (i < 2 ? a : b) + ((i & 1) != 0 ? side : -side));
        points[i].light = light;
        points[i].inside = float2((i & 1) != 0 ? 1 : -1, i < 2 ? 0 : 1);
        points[i].far = far;
    }
}

static const uint STREAKS = 32;

[shader("mesh")]
[numthreads(STREAKS, 1, 1)]
[outputtopology("triangle")]
void streaks(uint3 group : SV_GroupID, uint index : SV_GroupIndex, OutputVertices<Between, 128> points, OutputPrimitives<Face, 64> faces, OutputIndices<uint3, 64> corners)
{
    SetMeshOutputCounts(128, 64);
    Frame *frame = push.frame;
    uint which = group.x * STREAKS + index;
    float3 at = chance(which, 1) * BOX + push.went;
    float3 low = frame.now.eye + frame.now.ahead * 12 - BOX * 0.5;
    at = low + BOX * frac((at - low) / BOX);
    float size = 0.075 + 0.115 * chance(which, 2).x;
    float3 along = normalize(push.fall) * size;
    float3 there = at - frame.now.eye;
    float far = length(there), depth = dot(there, frame.now.ahead);
    float2 side = abs(float2(dot(there, frame.now.right) / dot(frame.now.right, frame.now.right), dot(there, frame.now.up) / dot(frame.now.up, frame.now.up))) / max(depth, 0.01);
    bool gone = which >= push.count || depth < CLOSEST || any(side > 1.1) || !open(frame, at);
    Between four[4];
    for (int i = 0; i < 4; i++) four[i] = { float4(0), float3(0), float2(0), 0 };
    if (!gone)
    {
        // The edges of the field melt away.
        float3 edge = abs(at - low - BOX * 0.5) / (BOX * 0.5);
        float fade = saturate((1 - max(edge.x, max(edge.y, edge.z))) * 5) * smoothstep(CLOSEST, CLOSEST * 3, depth);
        float3 light = lit(frame, at, normalize(there)) * float3(0.85, 0.95, 1.0) * fade;
        quad(frame, at, at + along, 0.0025, light, 0, four);
    }
    for (int i = 0; i < 4; i++) points[index * 4 + i] = four[i];
    uint first = index * 4;
    corners[index * 2] = first + uint3(0, 1, 2);
    corners[index * 2 + 1] = first + uint3(2, 1, 3);
    faces[index * 2] = { gone };
    faces[index * 2 + 1] = { gone };
}

static const uint SPLASHES = 4, PEARLS = 8;

[shader("mesh")]
[numthreads(SPLASHES, 1, 1)]
[outputtopology("triangle")]
void splashes(uint3 group : SV_GroupID, uint index : SV_GroupIndex, OutputVertices<Between, SPLASHES * PEARLS * 4> points, OutputPrimitives<Face, SPLASHES * PEARLS * 2> faces, OutputIndices<uint3, SPLASHES * PEARLS * 2> corners)
{
    SetMeshOutputCounts(SPLASHES * PEARLS * 4, SPLASHES * PEARLS * 2);
    Frame *frame = push.frame;
    uint which = group.x * SPLASHES + index;
    float age = frame.seconds / LIFE + chance(which, 3).z * 17;
    uint life = uint(floor(age));
    float t = frac(age) * LIFE;
    float3 h = chance(which, 4 + life);
    float2 low = frame.now.eye.xy + normalize(frame.now.ahead.xy + 1e-5) * FLOOR * 0.4 - FLOOR * 0.5;
    float2 at = low + FLOOR * frac((h.xy * FLOOR - low) / FLOOR);
    // It comes from high up and ends on whatever stands in the way: a roof, a rail, a head.
    float3 fall = normalize(push.fall);
    float3 begin = float3(at, frame.now.eye.z) - fall * 40;
    Dice dice = Dice.roll(uint2(which, life), 0, 23);
    Hit hit;
    float distance = 0;
    bool gone = which >= push.count || !closest(frame, begin, fall, 90, dice, hit, distance);
    float3 land = begin + fall * distance;
    float3 there = land - frame.now.eye;
    gone = gone || dot(there, frame.now.ahead) < 0.2;
    float3 light = gone ? 0 : lit(frame, land + float3(0, 0, 0.03), normalize(there)) * float3(0.85, 0.95, 1.0) * (1 - t / LIFE);
    for (uint i = 0; i < PEARLS; i++)
    {
        float turn = 2 * PI * (float(i) + dice.next()) / PEARLS;
        float3 speed = float3(cos(turn) * 0.5, sin(turn) * 0.5, 0.35 + 0.6 * dice.next()) * (0.35 + 0.7 * dice.next());
        float3 now = land + speed * t + float3(0, 0, 0.004 - 4.9 * t * t), next = now + (speed - float3(0, 0, 9.8 * t)) * 0.006;
        Between four[4];
        for (int k = 0; k < 4; k++) four[k] = { float4(0), float3(0), float2(0), 0 };
        if (!gone) quad(frame, now, next, 0.0016, light * 1.6, 0, four);
        uint first = (index * PEARLS + i) * 4, face = (index * PEARLS + i) * 2;
        for (int k = 0; k < 4; k++) points[first + k] = four[k];
        corners[face] = first + uint3(0, 1, 2);
        corners[face + 1] = first + uint3(2, 1, 3);
        faces[face] = { gone };
        faces[face + 1] = { gone };
    }
}

[shader("mesh")]
[numthreads(STREAKS, 1, 1)]
[outputtopology("triangle")]
void specks(uint3 group : SV_GroupID, uint index : SV_GroupIndex, OutputVertices<Between, 128> points, OutputPrimitives<Face, 64> faces, OutputIndices<uint3, 64> corners)
{
    SetMeshOutputCounts(128, 64);
    Frame *frame = push.frame;
    Dust *dust = push.dust;
    uint which = group.x * STREAKS + index;
    float3 whole = dust.half_size * 2, h = chance(which, 30 + dust.salt), k = chance(which, 60 + dust.salt);
    // Each goes its own small way as well.
    float3 off = h * whole + dust.drift * (0.5 + k.x) + float3(sin(frame.seconds * (0.21 + 0.2 * k.x) + k.y * 40), sin(frame.seconds * (0.17 + 0.2 * k.y) + k.z * 40), sin(frame.seconds * (0.13 + 0.1 * k.z) + k.x * 40)) * 0.09;
    off = (frac(off / whole) - 0.5) * whole;
    float3 inside = saturate((dust.half_size - abs(off)) / min(dust.half_size, 0.4));
    float s = sin(dust.yaw), c = cos(dust.yaw);
    float3 at = dust.middle + float3(off.x * c - off.y * s, off.x * s + off.y * c, off.z);
    float3 there = at - frame.now.eye;
    float far = length(there), depth = dot(there, frame.now.ahead);
    float2 side = abs(float2(dot(there, frame.now.right) / dot(frame.now.right, frame.now.right), dot(there, frame.now.up) / dot(frame.now.up, frame.now.up))) / max(depth, 0.01);
    bool gone = which >= push.count || depth < 0.25 || any(side > 1.05) || far > 9;
    float3 light = 0;
    if (!gone)
    {
        // The lamp that gives it the most, and whether it can see that one.
        float3 view = there / far;
        LampsHere here = LampsHere.of(frame, at);
        float best = 0, distance = 0;
        uint lamp_of = NONE;
        for (uint n = 0; n < here.count; n++)
        {
            uint i = here.lamp(n);
            float3 toward;
            float d;
            float worth = luminance(shine(frame.lamps[i], at, toward, d));
            if (frame.lamps[i].people_only == 0 && worth > best) { best = worth; lamp_of = i; }
        }
        if (lamp_of != NONE)
        {
            Lamp lamp = frame.lamps[lamp_of];
            float3 toward;
            light = shine(lamp, at, toward, distance);
            Dice dice = { which };
            if (blocked(frame, at, toward, distance - max(lamp.housing, 0.12), SHADOWS, dice)) light = 0;
            // It tumbles, and glints when it turns a side to the light.
            float turn = square(sin(frame.seconds * (0.5 + 1.3 * k.z) + k.x * 30));
            light *= 0.12 + 1.6 * pow(saturate(dot(view, toward) * 0.5 + 0.5), 5.0) + 0.5 * turn * turn;
        }
        light *= dust.color * (dust.bright * inside.x * inside.y * inside.z * smoothstep(0.25, 0.8, depth) * smoothstep(9.0, 5.0, far));
        gone = all(light <= 0);
    }
    Between four[4];
    for (int i = 0; i < 4; i++) four[i] = { float4(0), float3(0), float2(0), 0 };
    if (!gone)
    {
        // As high as it is wide, also where it is no wider than a pixel.
        float size = max(dust.size * (0.6 + 0.8 * k.y), 1.3 * depth * 2 * length(frame.now.right) / push.size.x);
        light *= square(dust.size * (0.6 + 0.8 * k.y) / size);
        float3 up = normalize(frame.now.up) * size;
        quad(frame, at - up * 0.5, at + up * 0.5, size, light, 0, four);
    }
    for (int i = 0; i < 4; i++) points[index * 4 + i] = four[i];
    uint first = index * 4;
    corners[index * 2] = first + uint3(0, 1, 2);
    corners[index * 2 + 1] = first + uint3(2, 1, 3);
    faces[index * 2] = { gone };
    faces[index * 2 + 1] = { gone };
}

[shader("fragment")]
float4 fragment(Between in) : SV_Target
{
    Frame *frame = push.frame;
    // The picture below was drawn smaller, so its depth is too.
    float behind = textures[frame.far][uint2(in.position.xy / push.size * frame.size)].r;
    if (behind > 0 && behind < in.far) discard;
    float soft = (1 - in.inside.x * in.inside.x) * smoothstep(0, 0.3, in.inside.y) * smoothstep(1, 0.7, in.inside.y);
    float clear = clear_along(frame, frame.now.eye, frame.now.ahead, in.far);
    return float4(in.light * (soft * clear * frame.exposure), 0);
}
