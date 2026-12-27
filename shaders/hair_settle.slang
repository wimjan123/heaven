// The counted strands become a cloud that can be looked up between its cells.
import table;

struct Push
{
    uint *sums;
    uint3 cells;
    uint out;
}
[[vk::push_constant]] Push push;

[shader("compute")]
// 128 together, which is what every card can do.
[numthreads(8, 8, 2)]
void settle(uint3 id : SV_DispatchThreadID)
{
    if (any(id >= push.cells)) return;
    uint index = (id.z * push.cells.y + id.y) * push.cells.x + id.x;
    uint sum = push.sums[index];
    written_volumes[push.out][id] = float(sum) / 4096.0;
    // Most of the cloud is empty, and stays that way.
    if (sum != 0) push.sums[index] = 0;
}
