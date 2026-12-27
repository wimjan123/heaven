// Which clusters of the blocks in view are worth drawing. Each thread looks at one of them.
import table;
import frame;
import corner;

// Up to 64 clusters of one thing.
struct Batch
{
    uint thing;
    uint first;
    uint count;
    // What is off by less was not loaded, or cannot be seen from here.
    float least;
}

struct Push
{
    Frame *frame;
    Batch *batches;
    // Thing and cluster, first for what is solid, then for what has holes and last for glass.
    uint2 *lists;
    // For each list: three numbers for the card, and how many there are.
    uint4 *args;
    // An error of this many metres shows at one metre.
    float least_error;
    uint room;
    uint count;
}
[[vk::push_constant]] Push push;

// Whether an error is large enough to see from here.
bool shows(Group group, Thing *thing, float scale)
{
    float3 middle = mul(thing.place, float4(group.middle, 1));
    float distance = max(length(middle - push.frame.now.eye) - group.radius * scale, push.frame.now.near);
    // A patch of ground that gives way was laid on the finest of it, so there it may not be far off.
    float least = (thing.flags & UNDER) != 0 ? push.least_error * 0.25 : push.least_error;
    return group.error * scale > least * distance;
}

bool in_view(View view, float3 at, float radius)
{
    float3 there = at - view.eye;
    float depth = dot(there, view.ahead);
    if (depth < -radius) return false;
    float wide = length(view.right), tall = length(view.up);
    float side = abs(dot(there, view.right)) / wide, high = abs(dot(there, view.up)) / tall;
    return side - depth * wide < radius * sqrt(1 + wide * wide) && high - depth * tall < radius * sqrt(1 + tall * tall);
}

[shader("compute")]
[numthreads(64, 1, 1)]
void choose(uint3 group : SV_GroupID, uint index : SV_GroupIndex)
{
    uint which = group.x + group.y * 1024;
    if (which >= push.count) return;
    Batch batch = push.batches[which];
    if (index >= batch.count) return;
    Thing *thing = &push.frame.things[batch.thing];
    Block *block = (Block *)thing.block;
    uint number = batch.first + index;
    Cluster cluster = block.clusters[number];
    float3x3 turn = transpose(float3x3(thing.place[0].xyz, thing.place[1].xyz, thing.place[2].xyz));
    float scale = sqrt(max(dot(turn[0], turn[0]), max(dot(turn[1], turn[1]), dot(turn[2], turn[2]))));
    if (!shows(block.groups[cluster.groups & 0xffff], thing, scale)) return;
    uint from = cluster.groups >> 16;
    if (from != 0xffff && block.groups[from].error > batch.least && shows(block.groups[from], thing, scale)) return;
    if (!in_view(push.frame.now, mul(thing.place, float4(cluster.middle, 1)), cluster.radius * scale)) return;

    list_up((thing.flags & HOLES) != 0 ? 1 : 0, uint2(batch.thing, number));
    if ((thing.flags & PANES) != 0) list_up(2, uint2(batch.thing, number));
}

void list_up(uint list, uint2 which)
{
    uint slot;
    InterlockedAdd(push.args[list].w, 1, slot);
    if (slot >= push.room) return;
    push.lists[list * push.room + slot] = which;
    // Rows of 1024 groups, because the card takes no more than 65535 along one side.
    InterlockedMax(push.args[list].y, slot / 1024 + 1);
}
