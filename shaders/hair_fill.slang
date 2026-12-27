// Fills the cloud of a head with a part of its strands.
import table;
import frame;
import hair;

struct Push
{
    Frame *frame;
    uint *sums;
    uint thing;
    uint count;
    // How much wider they are than all strands together would be.
    float wider;
}
[[vk::push_constant]] Push push;

static const float UNIT = 4096.0;
// Strands lie in bundles, and a ray meets a bundle more often than its share of the space says.
static const float THICKER = 1.5;

[shader("compute")]
[numthreads(64, 1, 1)]
void fill(uint3 id : SV_DispatchThreadID)
{
    if (id.x >= push.count) return;
    Frame *frame = push.frame;
    Thing *thing = &frame.things[push.thing];
    Hairdo *hair = thing.hair;
    Head head = frame.heads[hair.head];
    Strand strand = hair.strands[hair.first + id.x];
    StrandPoint *points = &hair.points[strand.first];
    Hang hang = Hang::of(frame, thing, strand, false);
    float3 last = 0;
    float last_width = 0;
    // Points closer together than the cells only cost time. The last one always counts.
    uint leap = uint(clamp(float(strand.count) * head.cell / max(strand.span, 1e-4), 1.0, 8.0));
    for (uint i = 0; i < strand.count; i = i + 1 == strand.count ? i + 1 : min(i + leap, strand.count - 1))
    {
        float3 at = (place_point(hair, strand, points[i], hang, false) - head.low) / head.cell;
        float width = width_at(hair, strand, points[i]) * push.wider / head.cell;
        float3 before = last;
        last = at;
        if (i > 0)
        {
            float long = length(at - before);
            // Something that is no number, or far outside, would send all threads to the same cell for seconds.
            if (!(long < 200.0)) continue;
            uint steps = uint(clamp(ceil(long * 1.2), 1.0, 32.0));
            for (uint n = 0; n < steps; n++)
            {
                float share = (float(n) + 0.5) / float(steps);
                float3 here = lerp(before, at, share) - 0.5;
                // The width times the length, as a part of the side of a cell. Seen from all sides on average, a strand covers pi / 4 of that.
                float amount = lerp(last_width, width, share) * long / float(steps) * 0.785 * THICKER * UNIT;
                int3 low = int3(floor(here));
                float3 inside = here - float3(low);
                for (uint corner = 0; corner < 8; corner++)
                {
                    int3 side = int3(corner & 1, corner >> 1 & 1, corner >> 2);
                    int3 cell = low + side;
                    if (any(cell < 0) || any(cell >= int3(head.cells))) continue;
                    float3 near = select(side == 1, inside, 1.0 - inside);
                    InterlockedAdd(push.sums[(cell.z * head.cells.y + cell.y) * head.cells.x + cell.x], uint(amount * near.x * near.y * near.z + 0.5));
                }
            }
        }
        last_width = width;
    }
}
