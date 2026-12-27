// Makes the patches of ground that gives way: `drape` lays one over the ground below it, and `press` brings it down where something pressed.
// Everything after this sees plain triangles.
import table;
import frame;
import corner;

struct Push
{
    Patch *patches;
    uint which;
}
[[vk::push_constant]] Push push;

// A point of a patch. Where a side meets a coarser neighbour, several of its points fall together on the ones that the neighbour has, so there
// is never a crack between them.
struct Knot
{
    uint index;
    // In squares of the bed.
    int2 at;
    uint level;

    static bool of(Patch *patch, uint index, out Knot knot)
    {
        int many = SOFT_TILE >> patch.level;
        knot = { index, int2(0), patch.level };
        int2 at = int2(index % (many + 1), index / (many + 1));
        if (at.y > many) return false;
        bool2 low = at == 0, high = at == many;
        if (any(low) || any(high))
        {
            if ((low.x || high.x) && (low.y || high.y)) knot.level = patch.corners >> (8 * ((high.x ? 1 : 0) + (high.y ? 2 : 0))) & 255;
            else
            {
                bool upright = low.x || high.x;
                uint side = upright ? (high.x ? 1 : 0) : (high.y ? 3 : 2);
                knot.level = patch.sides >> (8 * side) & 255;
                int step = 1 << (min(knot.level, 6u) - patch.level);
                int along = upright ? at.y : at.x;
                if (knot.level != SOFT_ENDS)
                {
                    along = (along + step / 2) / step * step;
                    if (upright) at.y = along; else at.x = along;
                    // It fell together with a corner.
                    if (along == 0 || along == many)
                    {
                        high = at == many;
                        knot.level = patch.corners >> (8 * ((high.x ? 1 : 0) + (high.y ? 2 : 0))) & 255;
                    }
                }
            }
        }
        knot.at = patch.first + at * (1 << patch.level);
        return true;
    }
}

[shader("compute")]
[numthreads(64, 1, 1)]
void drape(uint3 id : SV_DispatchThreadID)
{
    Patch *patch = &push.patches[push.which];
    Knot knot;
    if (!Knot.of(patch, id.x, knot)) return;
    Soft *soft = patch.soft;
    float3 at = float3(float2(knot.at) * soft.cell, patch.top);
    float3x3 turn = float3x3(soft.place[0].xyz, soft.place[1].xyz, soft.place[2].xyz);
    RayDesc ray = { mul(soft.place, float4(at, 1)), 0.0, mul(turn, float3(0, 0, -1)), patch.deep };
    RayQuery<RAY_FLAG_FORCE_NON_OPAQUE> query;
    query.TraceRayInline(tops[1], RAY_FLAG_NONE, patch.mask, ray);
    while (query.Proceed())
    {
        if (query.CandidateInstanceID() - patch.ground < patch.grounds_count) query.CommitNonOpaqueTriangleHit();
    }
    if (query.CommittedStatus() != COMMITTED_TRIANGLE_HIT)
    {
        patch.from[knot.index] = NONE;
        return;
    }
    Thing *ground = &((Thing *)patch.grounds)[query.CommittedInstanceID()];
    Hit hit = { query.CommittedInstanceID(), query.CommittedGeometryIndex(), query.CommittedPrimitiveIndex(), query.CommittedTriangleBarycentrics() };
    uint3 index = corners_of(ground, hit);
    Corner a = corner(ground, index.x), b = corner(ground, index.y), c = corner(ground, index.z);
    float2 inside = hit.inside;
    float3 place = a.at + (b.at - a.at) * inside.x + (c.at - a.at) * inside.y;
    at.z = mul(soft.back, float4(mul(ground.place, float4(place, 1)), 1)).z;
    float3x3 own = float3x3(ground.place[0].xyz, ground.place[1].xyz, ground.place[2].xyz), back = float3x3(soft.back[0].xyz, soft.back[1].xyz, soft.back[2].xyz);
    float3 normal = normalize(mul(back, mul(own, a.normal + (b.normal - a.normal) * inside.x + (c.normal - a.normal) * inside.y)));
    float3 tangent = mul(back, mul(own, a.tangent + (b.tangent - a.tangent) * inside.x + (c.tangent - a.tangent) * inside.y));
    tangent = squared(tangent, normal);
    bool left = (a.hand < 0) != (determinant(own) < 0);
    float4 color = a.color + (b.color - a.color) * inside.x + (c.color - a.color) * inside.y;
    uint4 bytes = uint4(round(saturate(color) * 255.0));
    patch.rest[knot.index] = at.z;
    patch.rest_frames[knot.index] = uint2(fold(normal), (fold(tangent) & ~1u) | (left ? 1 : 0));
    patch.uv[knot.index] = a.uv + (b.uv - a.uv) * inside.x + (c.uv - a.uv) * inside.y;
    if (patch.uv1 != nullptr) patch.uv1[knot.index] = a.uv1 + (b.uv1 - a.uv1) * inside.x + (c.uv1 - a.uv1) * inside.y;
    if (patch.colors != nullptr) patch.colors[knot.index] = bytes.r | bytes.g << 8 | bytes.b << 16 | bytes.a << 24;
    patch.from[knot.index] = query.CommittedInstanceID() << SOFT_GROUND | ground.parts[hit.part].material;
}

[shader("compute")]
[numthreads(64, 1, 1)]
void press(uint3 id : SV_DispatchThreadID)
{
    Patch *patch = &push.patches[push.which];
    Knot knot;
    if (!Knot.of(patch, id.x, knot)) return;
    // Where there is no ground there is no patch. Rays and the picture both leave out a triangle with such a point.
    if (patch.from[knot.index] == NONE)
    {
        patch.points[knot.index] = float3(asfloat(0x7fc00000u));
        patch.frames[knot.index] = 0;
        return;
    }
    float3 at = float3(float2(knot.at) * patch.soft.cell, patch.rest[knot.index]);
    uint2 frame = patch.rest_frames[knot.index];
    if (knot.level != SOFT_ENDS)
    {
        Give give = patch.soft.read_wide(knot.at, knot.level);
        if (give.high != 0 || any(give.slope != 0))
        {
            float3 normal = unfold(frame.x), tangent = unfold(frame.y);
            float much = takes(normal);
            at.z += give.high * much;
            normal = tilted(normal, give.slope * much);
            tangent = squared(tangent, normal);
            frame = uint2(fold(normal), (fold(tangent) & ~1u) | (frame.y & 1));
        }
    }
    patch.points[knot.index] = at;
    patch.frames[knot.index] = frame;
}
