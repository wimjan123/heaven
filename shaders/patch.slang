// Draws patches of ground that gives way: which triangle is in front, for every pixel. Eight by eight squares of a patch at once.
import table;
import frame;

struct Push
{
    Frame *frame;
    // The number of a thing, and above that which part of it.
    uint *list;
}
[[vk::push_constant]] Push push;

static const uint SIDE = 8;
static const uint PIECE = 26;

struct Between { float4 position : SV_Position; }

struct Face
{
    uint number : SV_PrimitiveID;
    bool gone : SV_CullPrimitive;
}

groupshared float4 clip[81];
groupshared bool bare[81];

static const uint THREADS = 64;

[shader("mesh")]
[numthreads(THREADS, 1, 1)]
[outputtopology("triangle")]
void mesh(uint3 group : SV_GroupID, uint index : SV_GroupIndex, OutputVertices<Between, 81> points, OutputPrimitives<Face, 128> faces, OutputIndices<uint3, 128> corners)
{
    uint entry = push.list[group.x + group.y * 1024];
    if (entry == NONE) { SetMeshOutputCounts(0, 0); return; }
    Frame *frame = push.frame;
    uint which = entry & ((1u << PIECE) - 1);
    Thing *thing = &frame.things[which];
    uint many = uint(SOFT_TILE) >> ((Patch *)thing.block).level, side = min(many, SIDE), across = max(many / SIDE, 1);
    uint2 first = uint2((entry >> PIECE) % across, (entry >> PIECE) / across) * SIDE;
    SetMeshOutputCounts((side + 1) * (side + 1), side * side * 2);
    for (uint i = index; i < (side + 1) * (side + 1); i += THREADS)
    {
        uint2 at = first + uint2(i % (side + 1), i / (side + 1));
        float3 local = thing.points[at.y * (many + 1) + at.x];
        bare[i] = isnan(local.x);
        clip[i] = bare[i] ? float4(0, 0, 0, 1) : frame.now.clip(mul(thing.place, float4(local, 1)));
        points[i] = { clip[i] };
    }
    GroupMemoryBarrierWithGroupSync();
    for (uint i = index; i < side * side * 2; i += THREADS)
    {
        uint2 at = uint2(i / 2 % side, i / 2 / side);
        // The same triangles in the same order as `grid` in heaven-render/src/bed.rs.
        uint a = at.y * (side + 1) + at.x, b = a + 1, c = b + side + 1, d = c - 1;
        bool other = ((at.x + at.y) & 1) != 0;
        uint3 of = (i & 1) == 0 ? uint3(a, b, other ? d : c) : other ? uint3(b, c, d) : uint3(a, c, d);
        corners[i] = of;
        Face face;
        // Which thing it is does not fit beside the triangle, so the fragment finds that back in the list.
        face.number = (group.x + group.y * 1024) << 7 | i;
        float4 p = clip[of.x], q = clip[of.y], r = clip[of.z];
        face.gone = bare[of.x] || bare[of.y] || bare[of.z] || determinant(float3x3(p.xyw, q.xyw, r.xyw)) == 0;
        if (!face.gone && min(p.w, min(q.w, r.w)) > 0)
        {
            // Nothing is drawn when no pixel has its middle inside.
            float2 one = p.xy / p.w, two = q.xy / q.w, three = r.xy / r.w;
            float2 low = (min(one, min(two, three)) * 0.5 + 0.5) * frame.size, high = (max(one, max(two, three)) * 0.5 + 0.5) * frame.size;
            face.gone = any(round(low - 0.002) == round(high + 0.002)) || any(high < 0) || any(low > frame.size);
        }
        faces[i] = face;
    }
}

[shader("fragment")]
uint2 fragment(Between in, uint number : SV_PrimitiveID) : SV_Target
{
    uint entry = push.list[number >> 7], which = entry & ((1u << PIECE) - 1), local = number & 127;
    uint many = uint(SOFT_TILE) >> ((Patch *)push.frame.things[which].block).level, side = min(many, SIDE), across = max(many / SIDE, 1);
    uint2 at = uint2((entry >> PIECE) % across, (entry >> PIECE) / across) * SIDE + uint2(local / 2 % side, local / 2 / side);
    return uint2(which << 8, (at.y * many + at.x) * 2 + (local & 1) + 1);
}
