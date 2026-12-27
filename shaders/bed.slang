// Ground that gives way: how deep and how firm it is at any place. heaven-render/src/bed.rs holds the matching structs.
//
// It counts in squares from the middle of its bed, and up is the Z of the bed. A point only goes up or down, so where it is seen from above
// stays the same, and whoever stands at a place can always ask what the ground does there.
import table;

// Squares along a side of a tile, as heaven_asset::TILE has it.
static const int SOFT_TILE = 64;
// On the card a tile has one row of its neighbours before it and two behind it, so a smooth read never looks further.
static const int SOFT_ROW = SOFT_TILE + 3;

struct SoftSlot
{
    int2 first;
    // Nothing in an empty slot.
    uint *dents;
}

// What the ground does at one place.
struct Give
{
    // Metres over how it lay, and how steep that is along X and Y.
    float high;
    float2 slope;
    // How firmly it is pressed together, from 0 to 1.
    float packed;
}

struct Soft
{
    // From the bed to the world, and back.
    float3x4 place;
    float3x4 back;
    // Metres of a square.
    float cell;
    // One less than there are slots.
    uint mask;
    // The tiles that there are lie between these, counted in tiles.
    int2 low, high;
    SoftSlot *slots;
    // What lies over this height, in metres of the bed, is something else, such as a bridge.
    float below;
    uint spare;

    // The squares of a tile that is so many tiles from the middle, or nothing where nobody touched the ground.
    uint *tile(int2 which)
    {
        if (any(which < low) || any(which >= high)) return nullptr;
        int2 first = which * SOFT_TILE;
        uint at = uint(which.x) * 0x9e3779b9u ^ uint(which.y) * 0x85ebca6bu;
        at ^= at >> 15;
        for (uint i = 0; i <= mask; i++)
        {
            SoftSlot slot = slots[at + i & mask];
            if (slot.dents == nullptr) return nullptr;
            if (all(slot.first == first)) return slot.dents;
        }
        return nullptr;
    }

    bool has(int2 which) { return tile(which) != nullptr; }

    float2 squares(float3 world) { return mul(back, float4(world, 1)).xy / cell; }

    // Whether a patch lies over this place of the world. `edge` squares at its border still show the ground below, where both are the same.
    bool covers(float3 world, float edge)
    {
        float3 there = mul(back, float4(world, 1));
        if (!(there.z < below)) return false;
        float2 at = there.xy / cell;
        int2 which = int2(floor(at / SOFT_TILE));
        if (!has(which)) return false;
        float2 inside = at - which * SOFT_TILE;
        int2 side = int2(inside.x < edge ? -1 : inside.x > SOFT_TILE - edge ? 1 : 0, inside.y < edge ? -1 : inside.y > SOFT_TILE - edge ? 1 : 0);
        if (side.x != 0 && !has(which + int2(side.x, 0))) return false;
        if (side.y != 0 && !has(which + int2(0, side.y))) return false;
        return side.x == 0 || side.y == 0 || has(which + side);
    }

    // A smooth curve through four squares each way. Straight lines between them would show in every low light.
    Give read(float2 at)
    {
        Give give = { 0, float2(0), 0 };
        int2 low = int2(floor(at));
        int2 which = int2(floor(at / SOFT_TILE));
        uint *dents = tile(which);
        if (dents == nullptr) return give;
        float2 t = at - low;
        float4 x = weights(t.x), y = weights(t.y), dx = slopes(t.x), dy = slopes(t.y);
        int2 from = low - which * SOFT_TILE;
        for (int j = 0; j < 4; j++)
        {
            for (int i = 0; i < 4; i++)
            {
                float2 own = unpack(dents[uint((from.y + j) * SOFT_ROW + from.x + i)]);
                give.high += own.x * x[i] * y[j];
                give.slope += own.x * float2(dx[i] * y[j], x[i] * dy[j]);
                give.packed += own.y * x[i] * y[j];
            }
        }
        give.slope /= cell;
        return give;
    }

    // One square, wherever it lies.
    float2 square(int2 at)
    {
        int2 which = int2(floor(float2(at) / SOFT_TILE));
        uint *dents = tile(which);
        if (dents == nullptr) return 0;
        int2 from = at - which * SOFT_TILE + 1;
        return unpack(dents[uint(from.y * SOFT_ROW + from.x)]);
    }

    // The same as a mean over as many squares as lie between two points of a coarse patch, which is a number that doubles with `level`.
    Give read_wide(int2 at, uint level)
    {
        if (level == 0) return read(float2(at));
        int half = 1 << (level - 1);
        // From so many of them. More would not show from where this is seen.
        int step = max(half / 8, 1);
        float3 sum = 0;
        float packed = 0, whole = 0, wide = 0;
        for (int y = -half; y <= half; y += step)
        {
            for (int x = -half; x <= half; x += step)
            {
                float weight = (abs(x) == half ? 0.5 : 1.0) * (abs(y) == half ? 0.5 : 1.0);
                float2 own = square(at + int2(x, y));
                sum += float3(own.x, own.x * x, own.x * y) * weight;
                packed += own.y * weight;
                whole += weight;
                wide += weight * x * x;
            }
        }
        return { sum.x / whole, sum.yz / (wide * cell), packed / whole };
    }

    static float2 unpack(uint word) { return float2(float(int(word) >> 10) / float(1 << 20), float(word & 1023) / 1023.0); }

    static float4 weights(float t)
    {
        float s = 1 - t;
        return float4(s * s * s, 4 - 6 * t * t + 3 * t * t * t, 4 - 6 * s * s + 3 * s * s * s, t * t * t) / 6;
    }

    static float4 slopes(float t)
    {
        float s = 1 - t;
        return float4(-s * s, t * (3 * t - 4), s * (4 - 3 * s), t * t) / 2;
    }
}

// Which way ground faces once it went down by so much. Untouched ground keeps its own number to the bit.
float3 tilted(float3 normal, float2 slope)
{
    if (all(slope == 0) || normal.z < 0.05) return normal;
    return normalize(float3(normal.xy / normal.z - slope, 1));
}

// How much of a dent a surface takes: all of it where it faces up, and nothing at the sides and the underside of a cushion.
float takes(float3 normal) { return smoothstep(0.05, 0.3, normal.z); }

// A tangent square to a normal, also when it was along that or nothing at all.
float3 squared(float3 tangent, float3 normal)
{
    float3 flat = tangent - normal * dot(normal, tangent), one, two;
    float size = length(flat);
    if (size > 1e-5) return flat / size;
    across(normal, one, two);
    return one;
}

// One tile of ground that gives way, as its own shape. It lies in the space of its bed.
struct Patch
{
    Soft *soft;
    // The things below it, in the order of `from`.
    void *grounds;
    // The ground as it lay: how high it is, how it faces and what is painted on it. Where a point is seen from above never changes, so that
    // stands only in `points`. The number of its thing stands above its material. Ground without a second place in textures, or without
    // colours, has nothing there.
    float *rest;
    uint2 *rest_frames;
    float2 *uv;
    float2 *uv1;
    uint *colors;
    uint *from;
    float3 *points;
    uint2 *frames;
    int2 first;
    // There is a point at every so many squares: 1 at level 0, and twice as many for each one more.
    uint level;
    // The level at which each side meets its neighbour, a byte each: left, right, front and back. And the same for the corners, along X first.
    uint sides;
    uint corners;
    // Where to begin to look for the ground, and how far.
    float top;
    float deep;
    // Which grounds are its own. Rays tell eight kinds apart, and beyond that its grounds are so many from this one.
    uint mask;
    uint ground;
    uint grounds_count;
}

static const uint SOFT_GROUND = 20;
// This side has no neighbour, and lies on the ground around it.
static const uint SOFT_ENDS = 255;
