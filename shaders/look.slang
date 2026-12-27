// What a surface is made of, and what a kind of surface gets to work with.
__exported import table;
__exported import outside;
__exported import ripples;

static const uint MATERIAL_BYTES = 320;

// Where to write how wide each texture should be. Only the pass that looks at pixels sets it.
static uint *wishes = nullptr;

// A picture that belongs to a material. NONE when it was not given.
struct Tex
{
    uint index;

    bool given() { return index != NONE; }

    float4 sample(float2 uv, float2 dx, float2 dy)
    {
        // Beyond the end of the list lies the memory of somebody else, and writing there stops the card.
        if (index == NONE) return 0;
        if (wishes != nullptr)
        {
            // The card takes up to eight steps along the longer side.
            float x = length(dx), y = length(dy);
            float step = max(min(x, y), max(x, y) / 8);
            InterlockedMax(wishes[index], uint(min(1.0 / max(step, 1e-5), 65536.0)));
        }
        return textures[NonUniformResourceIndex(index)].SampleGrad(samplers[WRAP], uv, dx, dy);
    }
}

// The place on a surface that is looked at.
struct Spot
{
    // In the world, and as the thing was modelled.
    float3 at;
    float3 local;
    // Where the thing itself stands.
    float3 origin;
    float3 normal;
    float3 tangent;
    float3 bitangent;
    // The flat side of the triangle, towards the viewer.
    float3 flat;
    // From the surface to the viewer.
    float3 view;
    float2 uv;
    float2 uv1;
    float4 color;
    // Where this is on the artwork of a piece of the library, in metres from its middle, to the right and up, and how much of that
    // falls in one pixel. It lies in the colours of the points (heaven-bake/src/wear/art.rs).
    float2 art;
    float2 art_across, art_down;
    // As it was modelled, in metres. Cloth takes its weave along from here.
    float3 rest;
    float3 rest_normal;
    float3 rest_tangent;
    float3 rest_bitangent;
    // How much of each wrinkle shows, or nothing for whoever has none.
    float *wrinkles;
    // How much of it falls in one pixel: over the surface in metres, and in uv.
    float3 across, down;
    float2 uv_across, uv_down;
    float2 uv1_across, uv1_down;
    float seconds;
    // Optional time and weather data.
    Outside *outside;
    // Waves on the water, or nothing while it is still.
    Ripples *ripples;
    // Seen by somebody instead of by a bounced ray, so detail matters.
    bool near;
    // Something pressed on this ground. Then it lies so many metres over how it was, which is less than nothing in a print and more in the rim
    // around it, it is pressed together so firmly, from 0 to 1, and it is so steep: metres down for each metre along.
    bool gives;
    float high;
    float packed;
    float lean;

    float4 read(Tex picture) { return picture.sample(uv, uv_across, uv_down); }
    float4 read(Tex picture, float scale) { return picture.sample(uv * scale, uv_across * scale, uv_down * scale); }

    // A normal out of a map with X and Y in it.
    float3 bump(float2 packed, float depth = 1.0)
    {
        float2 side = (packed * 2.0 - 1.0) * depth;
        return bend(float3(side, sqrt(saturate(1.0 - dot(side, side)))));
    }

    // A direction in the space of `rest`, as it points now.
    float3 turn(float3 way) { return tangent * dot(way, rest_tangent) + bitangent * dot(way, rest_bitangent) + normal * dot(way, rest_normal); }

    // The widest side of a pixel on the surface, in metres. Detail finer than this has to be gone.
    float pixel() { return max(length(across), length(down)); }

    float3 bend(float3 inside) { return normalize(tangent * inside.x + bitangent * inside.y + normal * inside.z); }
}

static const uint PLAIN = 0;
static const uint SKIN = 1;
static const uint EYE = 2;
static const uint STRAND = 3;

// Everything light needs to know. Begin with Surface.of(spot) and change what the kind cares about.
struct Surface
{
    float3 normal;
    float3 color;
    float metal;
    float rough;
    // 0.5 is the four percent of nearly everything.
    float specular;
    float3 glow;
    // The soft sheen of fibres seen from the side.
    float fuzz;
    // A clear layer on top, such as lacquer or a wet film.
    float coat;
    float occlusion;
    // Light that comes through a thin sheet.
    float through;
    // For skin, how far light travels under it, in millimetres.
    float scatter;
    // For hair, where it runs. For the rest, the grain of brushed metal.
    float3 along;
    uint model;

    static Surface of(Spot spot)
    {
        Surface it;
        it.normal = spot.normal;
        it.color = 0.5;
        it.metal = 0;
        it.rough = 0.5;
        it.specular = 0.5;
        it.glow = 0;
        it.fuzz = 0;
        it.coat = 0;
        it.occlusion = 1;
        it.through = 0;
        it.scatter = 0;
        it.along = spot.tangent;
        it.model = PLAIN;
        return it;
    }
}

interface ILook
{
    Surface look(Spot spot);
}

// Bits of the flags of a material. heaven-render/src/looks.rs writes them.
static const uint TWO_SIDED = 1;
static const uint FILM = 2;
// Drawn after everything else, over what lies behind it.
static const uint CLEAR = 4;
static const uint HIDDEN = 8;
// Cloth that one sees through: see looks/veil.slang.
static const uint VEIL = 16;

// The first bytes of every material. What a kind reads itself follows.
struct Material
{
    uint kind;
    uint flags;
    // Holes where this channel of this picture is lower. The picture may repeat.
    float clip;
    uint alpha;
    float2 alpha_scale;
    uint alpha_channel;
    uint spare;
}
