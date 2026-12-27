// Once a picture, every cell takes in what the rays of the last one brought, and a cell nobody asked for is given back.
import table;
import frame;
import cells;

struct Push
{
    Frame *frame;
    uint64_t *old_keys;
    uint *old_sums;
    uint2 *old_means;
    uint64_t *new_keys;
    uint *new_sums;
    uint2 *new_means;
    uint old_count;
    uint new_mask;
    float history;
    uint spare;
}
[[vk::push_constant]] Push push;

groupshared uint group_live;

[shader("compute")]
[numthreads(64, 1, 1)]
void settle(uint3 id : SV_DispatchThreadID, uint3 tid : SV_GroupThreadID)
{
    if (tid.x == 0) group_live = 0;
    GroupMemoryBarrierWithGroupSync();

    Frame *frame = push.frame;
    uint slot = id.x;
    bool occupied = false;
    if (slot <= frame.cell_mask)
    {
        if ((frame.flags & FRESH) != 0 || push.history == 0.0)
        {
            frame.cell_keys[slot] = 0;
            frame.cell_means[slot] = uint2(0, 0);
            for (uint i = 0; i < 4; i++) frame.cell_sums[slot * 4 + i] = 0;
        }
        else if (frame.cell_keys[slot] != 0)
        {
            uint count = frame.cell_sums[slot * 4 + 3];
            uint2 raw = frame.cell_means[slot];
            float3 rgb = cell_light(raw);
            // When the hour goes on, what was learned long ago says less.
            float most = frame.outside == nullptr ? MOST : clamp(frame.outside.patience, 4.0, MOST);
            float known = min(float((raw.y >> 16) & 0xff), most);
            uint age = raw.y >> 24;
            if (count > 0)
            {
                float3 light = float3(frame.cell_sums[slot * 4], frame.cell_sums[slot * 4 + 1], frame.cell_sums[slot * 4 + 2]) / (UNIT * count);
                rgb = lerp(rgb, light, count / (known + count));
                known = min(known + count, most);
                age = 0;
                for (uint i = 0; i < 4; i++) frame.cell_sums[slot * 4 + i] = 0;
                frame.cell_means[slot] = pack_cell_mean(rgb, round(known * push.history), age);
                occupied = true;
            }
            else
            {
                age += 1;
                if (age > 246)
                {
                    frame.cell_keys[slot] = 0;
                    frame.cell_means[slot] = uint2(0, 0);
                }
                else
                {
                    frame.cell_means[slot] = pack_cell_mean(rgb, round(known * push.history), age);
                    occupied = true;
                }
            }
        }
    }
    bool count_live = frame.wishes != nullptr && (frame.number & 7) == 0;
    if (occupied && count_live) InterlockedAdd(group_live, 1);
    GroupMemoryBarrierWithGroupSync();
    if (tid.x == 0 && group_live > 0 && count_live) InterlockedAdd(frame.wishes[WISHED_CELLS], group_live);
}

// Rehash live cells into a larger table without losing learned indirect light.
[shader("compute")]
[numthreads(64, 1, 1)]
void grow(uint3 id : SV_DispatchThreadID)
{
    uint slot = id.x;
    if (slot >= push.old_count) return;
    uint64_t key = push.old_keys[slot];
    if (key == 0) return;
    uint start = mix_bits(key);
    for (uint i = 0; i < STEPS; i++)
    {
        uint dst = (start + i) & push.new_mask;
        uint64_t old;
        InterlockedCompareExchange(push.new_keys[dst], 0ull, key, old);
        if (old == 0 || old == key)
        {
            push.new_means[dst] = push.old_means[slot];
            for (uint j = 0; j < 4; j++) push.new_sums[dst * 4 + j] = push.old_sums[slot * 4 + j];
            return;
        }
    }
}
