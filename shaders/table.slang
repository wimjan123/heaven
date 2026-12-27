// Everything on the card, by number. The order of the samplers is the order in heaven-gpu/src/device.rs.
[[vk::binding(0, 0)]] Texture2D<float4> textures[];
[[vk::binding(0, 0)]] Texture2D<uint4> numbers[];
[[vk::binding(0, 0)]] Texture3D<float4> volumes[];
[[vk::binding(1, 0)]] RWTexture2D<float4> images[];
[[vk::binding(1, 0)]] RWTexture2D<uint4> written_numbers[];
[[vk::binding(1, 0)]] RWTexture3D<float4> written_volumes[];
[[vk::binding(2, 0)]] SamplerState samplers[5];
[[vk::binding(3, 0)]] RaytracingAccelerationStructure tops[4];

static const uint WRAP = 0;
static const uint CLAMP = 1;
static const uint NEAREST = 2;
static const uint WRAP_NEAREST = 3;
static const uint CLAMP_SHARP = 4;

static const float PI = 3.14159265358979;
static const uint NONE = 0xffffffff;

float luminance(float3 color) { return dot(color, float3(0.2126, 0.7152, 0.0722)); }
float square(float value) { return value * value; }
float3 square3(float3 value) { return value * value; }

// A direction folded onto an octahedron, 16 bits a side. heaven_asset::pack::fold writes them.
float3 unfold(uint packed)
{
    float2 flat = float2(packed & 0xffff, packed >> 16) / 65535.0 * 2.0 - 1.0;
    float3 direction = float3(flat, 1.0 - abs(flat.x) - abs(flat.y));
    float under = saturate(-direction.z);
    direction.x += direction.x >= 0 ? -under : under;
    direction.y += direction.y >= 0 ? -under : under;
    return normalize(direction);
}

uint fold(float3 direction)
{
    float2 flat = direction.xy / (abs(direction.x) + abs(direction.y) + abs(direction.z));
    if (direction.z < 0) flat = (1.0 - abs(flat.yx)) * select(flat >= 0, 1.0, -1.0);
    uint2 whole = uint2(round(saturate(flat * 0.5 + 0.5) * 65535.0));
    return whole.x | whole.y << 16;
}

// Any two directions square to a normal (Duff and others, 2017).
void across(float3 normal, out float3 one, out float3 two)
{
    float side = normal.z >= 0 ? 1.0 : -1.0;
    float a = -1.0 / (side + normal.z), b = normal.x * normal.y * a;
    one = float3(1.0 + side * normal.x * normal.x * a, side * b, -side * normal.x);
    two = float3(b, side + normal.y * normal.y * a, -normal.y);
}

// Chance. Every pixel of every picture has its own row of numbers.
struct Dice
{
    uint state;

    static Dice roll(uint2 pixel, uint picture, uint salt)
    {
        Dice dice;
        dice.state = pixel.x + 4099u * pixel.y + 16777259u * picture + 2654435761u * salt;
        dice.whole();
        return dice;
    }

    [mutating] uint whole()
    {
        state = state * 747796405u + 2891336453u;
        uint word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
        return (word >> 22u) ^ word;
    }

    [mutating] float next() { return float(whole() >> 8) * (1.0 / 16777216.0); }
    [mutating] float2 pair() { float x = next(); return float2(x, next()); }
}
