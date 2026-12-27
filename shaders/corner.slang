// The corners of a triangle, from whichever way its thing keeps them. See heaven_asset::pack::Blocks for the second way.
import table;
import frame;

// `triangle` counts in what is drawn, for a block in its clusters, and not in what rays meet.
static const uint DRAWN = 0x80000000;
// Triangles in the number of a drawn one, behind the number of its cluster.
static const uint IN_CLUSTER = 7;

struct Hit
{
    uint thing;
    uint part;
    uint triangle;
    // Shares of the second and third corner.
    float2 inside;
}

struct BlockPoint
{
    uint2 at;
    uint normal;
    uint uv;
    uint tangent;
}

struct Cluster
{
    float3 middle;
    float radius;
    uint refs;
    uint triangles;
    // Points and triangles, a byte each.
    uint counts;
    // The group it is simplified with, and the one it came from.
    uint groups;
}

struct Group
{
    float3 middle;
    float radius;
    float error;
}

struct Block
{
    float3 origin;
    float step;
    float2 uv_at;
    float2 uv_step;
    BlockPoint *points;
    Cluster *clusters;
    Group *groups;
    uint16_t *refs;
    uint *triangles;
}

struct Corner
{
    float3 at;
    float3 old;
    float3 normal;
    float3 tangent;
    // Which way the bitangent points.
    float hand;
    float2 uv;
    float2 uv1;
    float4 color;
    // The same before it was bent.
    float3 rest;
    float3 rest_normal;
    float3 rest_tangent;
    float rest_hand;
}

float4 bytes(uint packed) { return float4(packed & 255, packed >> 8 & 255, packed >> 16 & 255, packed >> 24) / 255.0; }

float3 block_point(Block *block, uint index)
{
    uint2 at = block.points[index].at;
    return block.origin + float3(at.x & 0x1fffff, at.x >> 21 | (at.y & 0x3ff) << 11, at.y >> 10 & 0x1fffff) * block.step;
}

float2 block_uv(Block *block, uint index)
{
    uint uv = block.points[index].uv;
    return block.uv_at + float2(uv & 0xffff, uv >> 16) * block.uv_step;
}

uint3 corners_of(Thing *thing, Hit hit)
{
    if ((thing.flags & BLOCK) == 0)
    {
        Part part = thing.parts[hit.part];
        uint first = ((hit.triangle & DRAWN) != 0 ? part.first : part.rays) + (hit.triangle & ~DRAWN) * 3;
        return uint3(thing.indices[first], thing.indices[first + 1], thing.indices[first + 2]);
    }
    if ((hit.triangle & DRAWN) == 0)
    {
        uint16_t *rays = (uint16_t *)thing.indices;
        uint first = thing.parts[hit.part].first + hit.triangle * 3;
        return uint3(rays[first], rays[first + 1], rays[first + 2]);
    }
    Block *block = (Block *)thing.block;
    uint which = hit.triangle & ~DRAWN;
    Cluster *cluster = &block.clusters[which >> IN_CLUSTER];
    uint local = block.triangles[cluster.triangles + (which & ((1 << IN_CLUSTER) - 1))];
    uint16_t *refs = block.refs + cluster.refs;
    return uint3(refs[local & 255], refs[local >> 8 & 255], refs[local >> 16 & 255]);
}

float3 point_of(Thing *thing, uint index) { return (thing.flags & BLOCK) != 0 ? block_point((Block *)thing.block, index) : thing.points[index]; }

float2 uv_of(Thing *thing, uint index) { return (thing.flags & BLOCK) != 0 ? block_uv((Block *)thing.block, index) : thing.uv[index]; }

float3 normal_of(Thing *thing, uint index) { return unfold((thing.flags & BLOCK) != 0 ? ((Block *)thing.block).points[index].normal : thing.frames[index].x); }

// Whether a patch of ground that gives way took the place of this part of the ground, seen `edge` squares inside its border. Only the side that
// looks up: a floor keeps its underside.
bool pressed(Frame *frame, Hit hit, float3 at, float edge)
{
    Thing *thing = &frame.things[hit.thing];
    if ((thing.flags & UNDER) == 0) return false;
    for (uint left = thing.beds; left != 0; left &= left - 1)
    {
        Soft *soft = &frame.softs[firstbitlow(left)];
        if (!soft.covers(at, edge)) continue;
        float3x3 turn = float3x3(thing.place[0].xyz, thing.place[1].xyz, thing.place[2].xyz);
        float3 up = float3(soft.place[0].z, soft.place[1].z, soft.place[2].z);
        if (dot(mul(turn, normal_of(thing, corners_of(thing, hit).x)), up) > 0) return true;
    }
    return false;
}

Corner corner(Thing *thing, uint index)
{
    Corner it;
    it.color = 1;
    if ((thing.flags & BLOCK) != 0)
    {
        Block *block = (Block *)thing.block;
        BlockPoint from = block.points[index];
        it.at = it.old = block_point(block, index);
        it.normal = unfold(from.normal);
        float3 one, two;
        across(it.normal, one, two);
        float turn = float(from.tangent >> 1) * (2.0 * PI / 32768.0);
        it.tangent = one * cos(turn) + two * sin(turn);
        it.hand = (from.tangent & 1) != 0 ? -1.0 : 1.0;
        it.uv = it.uv1 = block_uv(block, index);
        it.rest = it.at;
        it.rest_normal = it.normal;
        it.rest_tangent = it.tangent;
        it.rest_hand = it.hand;
        return it;
    }
    it.at = thing.points[index];
    it.old = (thing.flags & BENDS) != 0 ? thing.old_points[index] : it.at;
    uint2 frame = thing.frames[index];
    it.normal = unfold(frame.x);
    it.tangent = unfold(frame.y);
    it.hand = (frame.y & 1) != 0 ? -1.0 : 1.0;
    it.uv = thing.uv[index];
    it.uv1 = thing.uv1 != nullptr ? thing.uv1[index] : it.uv;
    // A patch only goes up and down.
    it.rest = (thing.flags & PATCH) != 0 ? float3(it.at.xy, ((float *)thing.rest)[index]) : thing.rest[index];
    uint2 rest = thing.rest_frames[index];
    it.rest_normal = unfold(rest.x);
    it.rest_tangent = unfold(rest.y);
    it.rest_hand = (rest.y & 1) != 0 ? -1.0 : 1.0;
    if (thing.colors != nullptr) it.color = bytes(thing.colors[index]);
    return it;
}
