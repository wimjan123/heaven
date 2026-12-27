// What every stroke shares: its square, how it is turned, what cuts it off and how it lies over the picture. A shader of a consumer
// imports this, so that a pass of its own behaves like any other stroke. See docs/using-as-engine.md.
__exported import table;

// One square of the picture with something in it. The kinds are those of heaven-render/src/words.rs.
struct Mark
{
    float2 low, high;
    // Where a letter lies in the picture with all letters, or which part of a picture is shown.
    float2 from, to;
    float4 ink;
    float4 about;
    // From its own pixels to those of the picture: two columns and a step.
    float4 turn;
    float2 step;
    uint kind;
    // The number of a texture.
    uint picture;
    uint clip;
    uint first, count;
    uint mix;
    float wide;
    float angle;
    float share;
    uint spare;
    float4 border;
}

// `back` and `off` go from the picture to its own pixels.
struct Clip
{
    float2 low, high;
    float4 radii;
    float4 back;
    float2 off;
    // The one around it.
    uint outer;
    uint spare;
}

struct Stop
{
    float4 ink;
    float at;
    float3 spare;
}

struct Push
{
    Mark *marks;
    Clip *clips;
    Stop *stops;
    // Of a pass of a consumer: where its data lies, and the numbers of its textures.
    uint64_t data;
    uint4 pictures;
    float2 size;
    // Whether strokes lie over each other as light. Then the picture takes light, and the card makes numbers of a screen of it.
    uint light;
    // The first mark of those that are drawn together.
    uint first;
}
[[vk::push_constant]] Push push;

static const uint LETTER = 0;
static const uint PLAIN = 1;
static const uint SHADE = 2;
static const uint FADE = 3;
static const uint EDGE = 4;
static const uint BODY = 5;
static const uint SHADOW = 6;
static const uint SIGN = 7;
static const uint PHOTO = 8;
static const uint CARD = 9;
static const uint GRADIENT = 10;
static const uint IMAGE = 11;
static const uint OWN = 12;

struct Corner
{
    // In the picture, with half a pixel for the middle of the first one.
    float4 at : SV_Position;
    // Pixels from the upper left corner of the mark, before it was turned.
    float2 here : PLACE;
    nointerpolation uint mark : MARK;
}

// Columns of the inverse transform, in local pixels per screen pixel.
float4 inverse_turn(float4 turn)
{
    return float4(turn.w, -turn.y, -turn.z, turn.x) / (turn.x * turn.w - turn.y * turn.z);
}

Corner corner_of(uint corner, uint mark)
{
    mark += push.first;
    static const float2 corners[] = { float2(0, 0), float2(1, 0), float2(0, 1), float2(0, 1), float2(1, 0), float2(1, 1) };
    Mark *it = &push.marks[mark];
    // A soft edge reaches half a pixel out, whatever the size of a pixel is in there.
    float4 back = inverse_turn(it.turn);
    float2 room = it.kind >= CARD ? float2(length(back.xz), length(back.yw)) : 0;
    Corner out;
    float2 size = it.high - it.low;
    out.here = lerp(-room, size + room, corners[corner]);
    float2 own = it.low + out.here;
    float2 at = (it.turn.xy * own.x + it.turn.zw * own.y + it.step) / push.size;
    out.at = float4(at.x * 2 - 1, 1 - at.y * 2, 0, 1);
    out.mark = mark;
    return out;
}

// A one-screen-pixel transition along the normal, including under nonuniform scale and shear.
// Use the analytic normal because neighboring lanes can follow different clip chains.
float coverage(float2 at, float2 size, float4 radii, float4 back)
{
    float2 half_size = size / 2, from = at - half_size;
    float radius = from.y < 0 ? (from.x < 0 ? radii.x : radii.y) : (from.x < 0 ? radii.w : radii.z);
    radius = clamp(radius, 0, min(half_size.x, half_size.y));
    float2 delta = abs(from) - half_size + radius;
    float2 corner = max(delta, 0);
    float far = length(corner);
    float away = min(max(delta.x, delta.y), 0) + far - radius;
    float2 normal = far > 0 ? corner / far : (delta.x > delta.y ? float2(1, 0) : float2(0, 1));
    normal *= select(from < 0, -1.0, 1.0);
    float pixel = length(float2(dot(normal, back.xy), dot(normal, back.zw)));
    return saturate(0.5 - away / max(pixel, 1e-6));
}

// How much of this pixel the groups around a stroke leave of it.
float clipped(Corner corner)
{
    float share = 1;
    for (uint index = push.marks[corner.mark].clip; index != NONE && share > 0; index = push.clips[index].outer)
    {
        Clip *it = &push.clips[index];
        float2 own = it.back.xy * corner.at.x + it.back.zw * corner.at.y + it.off - it.low;
        share = min(share, coverage(own, it.high - it.low, it.radii, it.back));
    }
    return share;
}

float3 light_of(float3 screen) { return select(screen <= 0.04045, screen / 12.92, pow(max(screen + 0.055, 0) / 1.055, 2.4)); }
float3 screen_of(float3 light) { return select(light <= 0.0031308, light * 12.92, 1.055 * pow(max(light, 0), 1 / 2.4) - 0.055); }

// The end of every fragment: a colour as the screen shows it, and how much of it there is.
float4 over(float3 screen, float share) { return float4((push.light != 0 ? light_of(screen) : screen) * share, share); }
float4 over_light(float3 light, float share) { return float4((push.light != 0 ? light : screen_of(light)) * share, share); }

// For a pass of a consumer: its mark, where in it this pixel lies from 0 to 1, and how much its groups leave of it.
Mark *mark_of(Corner corner) { return &push.marks[corner.mark]; }
float2 place_of(Corner corner) { Mark *it = mark_of(corner); return corner.here / (it.high - it.low); }
float share_of(Corner corner)
{
    Mark *it = mark_of(corner);
    return it.share * min(clipped(corner), coverage(corner.here, it.high - it.low, 0, inverse_turn(it.turn)));
}
