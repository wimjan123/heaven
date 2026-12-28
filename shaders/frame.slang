// What the processor tells the card about one picture. heaven-render/src/shared.rs holds the same structs.
import table;
__exported import hairdo;
__exported import outside;
__exported import ripples;
__exported import bed;

struct View
{
    float3 eye;
    float near;
    // From the middle of the picture to its right and top edge, one metre away.
    float3 right;
    float3 up;
    float3 ahead;
    // In parts of the picture, half is one edge.
    float2 jitter;

    // Where a point falls: 0 to 1 from the top left, and metres along the view.
    float3 see(float3 at)
    {
        float3 there = at - eye;
        float depth = dot(there, ahead);
        float2 side = float2(dot(there, right) / dot(right, right), dot(there, up) / dot(up, up)) / depth;
        return float3(side.x * 0.5 + 0.5, 0.5 - side.y * 0.5, depth);
    }

    float4 clip(float3 at)
    {
        float3 there = at - eye;
        float depth = dot(there, ahead);
        float2 side = float2(dot(there, right) / dot(right, right), dot(there, up) / dot(up, up));
        // A pixel looks a little beside its middle, so everything is drawn shifted the other way.
        return float4(side + float2(-jitter.x, jitter.y) * 2.0 * depth, near, depth);
    }

    // Not of length one: its part along the view is one metre.
    float3 ray(float2 uv) { return ahead + right * (uv.x * 2.0 - 1.0) + up * (1.0 - uv.y * 2.0); }
}

struct Part
{
    uint first;
    uint material;
    // The first of what rays meet of it, which may be coarser than what is drawn.
    uint rays;
    // Where the paint is that it wore before, see `changed` in the frame. 0 when that is the same.
    uint previous;
}

// With `previous`: the paint changed in one of the last few pictures, and not in this one.
static const uint EARLIER = 1u << 31;

static const uint BENDS = 1;
static const uint HAIR = 2;
static const uint PERSON = 4;
static const uint BLOCK = 8;
static const uint HOLES = 16;
static const uint PANES = 32;
// Rays meet a coarser shape of it, which may lie in front of what is drawn or below her skin.
static const uint COARSE = 64;
// One tile of ground that gives way: see Patch in bed.slang, which `block` points to.
static const uint PATCH = 128;
// How much of a thing is gone stands above this, as a share of 255.
static const uint GONE = 8;
// And above that how much of a thing that leaves is gone, see leave.slang.
static const uint LEAVES = 24;
// Patches lie over a part of it, and there it is neither drawn nor met.
static const uint UNDER = 1 << 16;
// It gives way itself.
static const uint GIVES = 1 << 17;

struct Thing
{
    // Rows of where it stands, now and in the last picture.
    float3x4 place;
    float3x4 before;
    float3 *points;
    float3 *old_points;
    uint2 *frames;
    float2 *uv;
    float2 *uv1;
    uint *colors;
    // Points and frames as they were modelled, so that a weave stays on the cloth while it moves.
    float3 *rest;
    uint2 *rest_frames;
    // How much of each wrinkle this face shows, 44 numbers, or nothing. The order is in heaven-asset/src/wrinkles.rs.
    float *wrinkles;
    uint *indices;
    Part *parts;
    // Only with HAIR, and then nothing of the triangles above.
    Hairdo *hair;
    uint flags;
    uint id;
    // For something that never bends, all of it in one: see corner.slang.
    uint8_t *block;
    // How far what rays meet may be from what is drawn, in metres.
    float loose;
    // Its place in the wishes for blocks.
    uint which;
    // With UNDER a bit for each bed that lies on it, and with GIVES the number of its own.
    uint beds;
    uint spare;
}

// Watch the kinds in heaven-render/src/frame.rs.
static const uint SPHERE = 0;
static const uint SPOT = 1;
static const uint SUN = 2;
static const uint PANEL = 3;

struct Lamp
{
    float3 at;
    float radius;
    // Candela, or lux for a sun.
    float3 power;
    float reach;
    float3 ahead;
    float outer;
    float inner;
    uint kind;
    // Its second bit says that its beam is seen in smoke.
    uint shadow;
    uint people_only;
    float3 across;
    float3 up;
    // How much of it shows in shiny things.
    float mirrored;
    // How far around it nothing throws its shadow.
    float housing;
}

struct Frame
{
    View now;
    View before;
    uint2 size;
    uint number;
    float seconds;
    Thing *things;
    uint8_t *materials;
    Lamp *lamps;
    uint lamp_count;
    // Multiplies light before anything looks at the picture.
    float exposure;
    float3 sky;
    float spread;
    // The memory of bounced light.
    uint64_t *cell_keys;
    uint *cell_sums;
    uint2 *cell_means;
    // Clouds of hair that dim light.
    Head *heads;
    uint cell_mask;
    uint flags;
    // Pictures, by number. The first of each pair is for reading.
    uint visible, depth;
    uint surface, surface_out;
    uint color_out, normal_out, diffuse_out, specular_out;
    uint motion_out, distance_out, far, far_out;
    // Columns of mist, see haze.slang.
    void *hazes;
    uint haze_count;
    uint head_count;
    // The picture of the sky, and the haze over far things: see air.slang.
    uint dome;
    float3 fog_color;
    float fog_thick;
    float fog_fall;
    float fog_height;
    float fog_start;
    float fog_least;
    // What is drawn in blocks may be off by this much for every metre that it is away.
    float loose;
    // Who reaches where: see lamp.slang.
    void *lamp_lists;
    // What this picture would like to have, or nothing: see heaven-render/src/wishes.rs.
    uint *wishes;
    // Steam, smoke and breath, or nothing: see smoke.slang.
    void *smoke;
    // Optional time and weather data: see outside.slang.
    Outside *outside;
    // Waves on the water, or nothing while it is still: see ripples.slang.
    Ripples *ripples;
    // Only when the light is split, see shade.slang.
    uint matte_out, shine_out, air_out, way_out, gleam_out;
    // The first cloth in front of all that hides something, or NONE when nobody wears such a thing. And the same for writing: gather.slang puts what veils.slang needs
    // in its place.
    uint veil, veil_out;
    // How much snow lies on whoever stands under the open sky, from 0 to 1.
    float powder;
    // Optional elevation range (dir.z low..high) over which a static sky dome clears through fog when outside is null.
    float2 fog_dome_horizon;
    // Ground that gives way, or nothing.
    Soft *softs;
    // What repainted materials were before, or nothing while none changed. Part.previous counts from one.
    uint8_t *changed;
    // The same number for every material, for ground that gives way: its part does not say what it is made of.
    uint *slots;
    // Pictures since `before`, while a thing only knows where it was one picture ago.
    float pace;
    uint spare;

    // One of 64 pixels says what it sees, and another one every picture. After a cut or leap all of them do.
    uint *wishes_at(uint2 pixel)
    {
        uint turn = number * 37 % 64;
        if ((flags & (FRESH | LEAPS)) != 0 || all(pixel % 8 == uint2(turn % 8, turn / 8))) return wishes;
        return nullptr;
    }
}

static const uint WISHED_BLOCKS = 8192;
static const uint MOST_BLOCKS = 1 << 15;
static const uint WISHED_CELLS = WISHED_BLOCKS + MOST_BLOCKS + 2;

// How a block is in the picture: somebody looks at it, or a ray met it and it throws a shadow or stands in a mirror.
static const uint SAW = 1;
static const uint MET = 2;

void saw(uint *wishes, Thing *thing, uint how = SAW)
{
    if (wishes != nullptr && (thing.flags & BLOCK) != 0 && thing.which < MOST_BLOCKS) InterlockedOr(wishes[WISHED_BLOCKS + thing.which], how);
}

// Colours darker than this are not divided out of the light, because nothing would be left to divide by.
static const float LEAST_COLOR = 0.01;

// In the second number of `veil`: this is somebody's skin or clothes behind thin cloth of her own.
static const uint UNDER_THIN = 0x8000;

static const uint FRESH = 1;
static const uint NO_BOUNCE = 2;
static const uint NO_SKIN = 4;
// The camera is suddenly somewhere else, while the room and its light stay.
static const uint LEAPS = 8;
static const uint ALL_GLASS = 16;
static const uint STATIONARY = 32;
