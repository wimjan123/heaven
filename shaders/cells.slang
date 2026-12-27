// The memory of bounced light. Space is cut into cells that grow with distance, and each one remembers how much light leaves
// the surfaces in it. A ray that lands in a known cell reads it, so light can bounce on for ever at the price of one bounce.
import table;
import frame;

static const uint STEPS = 8;
static const float UNIT = 1024.0;
// How many answers a cell keeps before old ones fade.
static const float MOST = 128.0;

float cell_size(Frame *frame, float3 at)
{
    float distance = length(at - frame.now.eye);
    return 0.06 * exp2(floor(log2(max(distance, 2.0) * 0.5)));
}

uint64_t cell_key(Frame *frame, float3 at, float3 normal, inout Dice dice)
{
    float size = cell_size(frame, at);
    // Shaken by half a cell, so that the borders dissolve instead of showing up as squares.
    float3 one, two;
    across(normal, one, two);
    float2 shake = dice.pair() - 0.5;
    at += (one * shake.x + two * shake.y) * size;
    int3 cell = int3(floor(at / size + normal * 0.25));
    float3 size3 = abs(normal);
    uint side = size3.x > size3.y && size3.x > size3.z ? (normal.x > 0 ? 0 : 1) : size3.y > size3.z ? (normal.y > 0 ? 2 : 3) : (normal.z > 0 ? 4 : 5);
    uint level = uint(round(log2(size / 0.06)));
    uint64_t key = uint64_t(cell.x & 0x1ffff) | uint64_t(cell.y & 0x1ffff) << 17 | uint64_t(cell.z & 0x1ffff) << 34 | uint64_t(level & 15) << 51 | uint64_t(side) << 55;
    return key | 1ull << 63;
}

uint mix_bits(uint64_t key)
{
    key ^= key >> 33; key *= 0xff51afd7ed558ccdull; key ^= key >> 33; key *= 0xc4ceb9fe1a85ec53ull; key ^= key >> 33;
    return uint(key);
}

uint find_cell(Frame *frame, uint64_t key)
{
    uint start = mix_bits(key);
    for (uint i = 0; i < STEPS; i++)
    {
        uint slot = start + i & frame.cell_mask;
        uint64_t old = frame.cell_keys[slot];
        if (old == key) return slot;
        if (old == 0)
        {
            InterlockedCompareExchange(frame.cell_keys[slot], 0ull, key, old);
            if (old == 0 || old == key) return slot;
        }
    }
    return NONE;
}

void teach(Frame *frame, uint slot, float3 light)
{
    // More than this many answers in one picture say nothing new, and the sum of them would run over the end of its number.
    if (slot == NONE || any(isnan(light)) || frame.cell_sums[slot * 4 + 3] > 8192) return;
    uint3 whole = uint3(min(light, 200.0) * UNIT);
    InterlockedAdd(frame.cell_sums[slot * 4], whole.r);
    InterlockedAdd(frame.cell_sums[slot * 4 + 1], whole.g);
    InterlockedAdd(frame.cell_sums[slot * 4 + 2], whole.b);
    InterlockedAdd(frame.cell_sums[slot * 4 + 3], 1);
}

// Each cell stores RGB radiance as three half-floats plus 8-bit sample count (0..128) and 8-bit idle age (0..246).
// These conversions need nothing that a card may lack, and f16tof32 does.
float3 cell_light(uint2 packed) { return float3(unpackHalf2x16ToFloat(packed.x), unpackHalf2x16ToFloat(packed.y).x); }

float4 unpack_cell_mean(uint2 packed)
{
    float3 rgb = cell_light(packed);
    float known = float((packed.y >> 16) & 0xff);
    float age = float(packed.y >> 24) / 256.0;
    return float4(rgb, known + age);
}

uint2 pack_cell_mean(float3 rgb, float known, uint age)
{
    float3 light = clamp(rgb, 0.0, 65000.0);
    uint k = min(uint(known), 255u);
    return uint2(packHalf2x16(light.rg), packHalf2x16(float2(light.b, 0)) | (k << 16) | (min(age, 255u) << 24));
}
