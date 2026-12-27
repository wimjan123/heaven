// Draws the clusters that `choose` picked: which triangle is in front, for every pixel.
import table;
import frame;
import look;
import corner;
import holes;
#ifdef GLASS
import pane;
#endif

struct Push
{
    Frame *frame;
    uint2 *list;
    uint4 *args;
    // As long as the list is.
    uint64_t room;
}
[[vk::push_constant]] Push push;

struct Between
{
    float4 position : SV_Position;
#ifdef WITH_HOLES
    float2 uv;
    float3 at : PLACE;
#endif
}

struct Face
{
    // Place in the list and triangle. The compiler (2026.24.2) cannot hand over anything else that belongs to a triangle.
    uint number : SV_PrimitiveID;
    bool gone : SV_CullPrimitive;
}

groupshared float4 clip[128];

static const uint THREADS = 64;

[shader("mesh")]
[numthreads(THREADS, 1, 1)]
[outputtopology("triangle")]
void mesh(uint3 group : SV_GroupID, uint index : SV_GroupIndex, OutputVertices<Between, 128> points, OutputPrimitives<Face, 128> faces, OutputIndices<uint3, 128> corners)
{
    uint slot = group.x + group.y * 1024;
    if (slot >= min(push.args.w, uint(push.room))) { SetMeshOutputCounts(0, 0); return; }
    uint2 which = push.list[slot];
    Frame *frame = push.frame;
    Thing *thing = &frame.things[which.x];
    Block *block = (Block *)thing.block;
    Cluster cluster = block.clusters[which.y];
    uint point_count = cluster.counts & 255, count = cluster.counts >> 8 & 255;
    SetMeshOutputCounts(point_count, count);
    uint16_t *refs = block.refs + cluster.refs;
    for (uint i = index; i < point_count; i += THREADS)
    {
        Between out;
        float3 at = mul(thing.place, float4(block_point(block, refs[i]), 1));
        out.position = frame.now.clip(at);
#ifdef WITH_HOLES
        out.at = at;
        out.uv = block_uv(block, refs[i]);
#endif
        clip[i] = out.position;
        points[i] = out;
    }
    GroupMemoryBarrierWithGroupSync();
    float3x3 turn = float3x3(thing.place[0].xyz, thing.place[1].xyz, thing.place[2].xyz);
    bool mirrored = determinant(turn) < 0;
    for (uint i = index; i < count; i += THREADS)
    {
        uint packed = block.triangles[cluster.triangles + i];
        uint3 at = uint3(packed & 255, packed >> 8 & 255, packed >> 16 & 255);
        uint part = packed >> 24;
        corners[i] = at;
        Face out;
        out.number = slot << IN_CLUSTER | i;
        uint flags = ((Material *)(frame.materials + uint64_t(thing.parts[part].material) * MATERIAL_BYTES)).flags;
#ifdef GLASS
        out.gone = (flags & (HIDDEN | CLEAR)) != CLEAR;
#else
        out.gone = (flags & (HIDDEN | CLEAR)) != 0;
#endif
        if (!out.gone)
        {
            float4 a = clip[at.x], b = clip[at.y], c = clip[at.z];
            bool two_sided = (flags & TWO_SIDED) != 0;
            // Its side towards us, right also when a corner is behind the lens.
            float side = determinant(float3x3(a.xyw, b.xyw, c.xyw));
            if (side == 0 || (!two_sided && (side > 0) != mirrored)) out.gone = true;
            else if (min(a.w, min(b.w, c.w)) > 0)
            {
                // Nothing is drawn when no pixel has its middle inside.
                float2 pa = a.xy / a.w, pb = b.xy / b.w, pc = c.xy / c.w;
                float2 low = (min(pa, min(pb, pc)) * 0.5 + 0.5) * frame.size, high = (max(pa, max(pb, pc)) * 0.5 + 0.5) * frame.size;
                out.gone = any(round(low - 0.002) == round(high + 0.002)) || any(high < 0) || any(low > frame.size);
            }
        }
        faces[i] = out;
    }
}

#ifdef GLASS
[shader("fragment")]
Through fragment(Between in, uint number : SV_PrimitiveID)
#else
[shader("fragment")]
uint2 fragment(Between in, uint number : SV_PrimitiveID) : SV_Target
#endif
{
    uint2 which = push.list[number >> IN_CLUSTER];
    uint triangle = number & ((1 << IN_CLUSTER) - 1);
    Thing *thing = &push.frame.things[which.x];
    Block *block = (Block *)thing.block;
    uint part = block.triangles[block.clusters[which.y].triangles + triangle] >> 24;
    uint2 seen = uint2(which.x << 8 | part, (which.y << IN_CLUSTER | triangle) + 1);
#ifdef WITH_HOLES
    Material *material = (Material *)(push.frame.materials + uint64_t(thing.parts[part].material) * MATERIAL_BYTES);
    if (hole(material, in.uv, uint2(in.position.xy), push.frame.number, seen.x)) discard;
    if (sunk(push.frame, { which.x, part, (seen.y - 1) | DRAWN, float2(0) }, in.at)) discard;
    if (gone(thing.flags, uint2(in.position.xy), push.frame.number)) discard;
#endif
#ifdef GLASS
    return look_through(push.frame, seen, uint2(in.position.xy));
#else
    return seen;
#endif
}
