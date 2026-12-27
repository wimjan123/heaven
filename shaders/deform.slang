// A body follows its bones, once for each picture. Everything after this sees plain triangles.
import table;
import bed;
import flesh;

// What a point of the simulated cage does to the drawn cloth: turn it around `from` and bring it to `to`. heaven-anim/src/cloth.rs
// makes them, and its function `carry` is the same as the one here.
struct Shift
{
    float4 from;
    float4 to;
    float4 turn;
}

// Which three points of the cage carry a drawn point.
struct Tie
{
    uint16_t points[3];
    uint8_t shares[4];
}

// Something that gives way itself: from the space that its points end up in to its bed, and back.
struct Over
{
    float3x4 to;
    float3x4 back;
    Soft *soft;
    // For each point how much of a dent it takes, see `takes`. Its looks need that as well.
    float *takes;
}

struct Push
{
    float3 *points;
    uint2 *frames;
    uint16_t *joints;
    uint16_t *weights;
    float3x4 *bones;
    float3 *out_points;
    uint2 *out_frames;
    Tie *ties;
    Shift *shifts;
    // How much each point gives way under clothes.
    uint8_t *tuck;
    uint count;
    uint influences;
    Over *over;
    // What is firm around this skin, or nothing.
    Press *press;
}
[[vk::push_constant]] Push push;

float3 turned(float4 q, float3 v) { return v + 2.0 * cross(q.xyz, cross(q.xyz, v) + q.w * v); }

// Metres that skin goes inwards where it lies well under a piece of clothing.
static const float TUCK = 0.014;

[shader("compute")]
[numthreads(64, 1, 1)]
void deform(uint3 id : SV_DispatchThreadID)
{
    uint point = id.x;
    if (point >= push.count) return;
    float3x4 place = float3x4(0);
    for (uint i = 0; i < push.influences; i++)
    {
        float weight = float(push.weights[point * push.influences + i]) / 65535.0;
        if (weight == 0) break;
        place += push.bones[push.joints[point * push.influences + i]] * weight;
    }
    if (push.influences == 0) place = float3x4(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0);
    float3 at = mul(place, float4(push.points[point], 1)), carried = at;
    uint2 frame = push.frames[point];
    float3x3 turn = float3x3(place[0].xyz, place[1].xyz, place[2].xyz);
    float3 normal = normalize(mul(turn, unfold(frame.x))), tangent = normalize(mul(turn, unfold(frame.y)));
    if (push.tuck != nullptr) at -= normal * (float(push.tuck[point]) / 255.0 * TUCK);
    // Its core stays where it is when skin goes in under clothes.
    carried = at;
    if (push.ties != nullptr)
    {
        Tie tie = push.ties[point];
        float3 to = 0, up = 0, along = 0;
        uint whole = 0;
        for (uint i = 0; i < 3; i++)
        {
            uint share = tie.shares[i];
            if (share == 0) continue;
            Shift shift = push.shifts[tie.points[i]];
            float part = share / 255.0;
            to += (shift.to.xyz + turned(shift.turn, at - shift.from.xyz)) * part;
            up += turned(shift.turn, normal) * part;
            along += turned(shift.turn, tangent) * part;
            whole += share;
        }
        // Without shares it only follows the bones, such as a collar.
        if (whole > 0)
        {
            float fitted = float(tie.shares[3]) / 255.0;
            at = lerp(to, at, fitted);
            normal = normalize(lerp(up, normal, fitted));
            tangent = normalize(lerp(along, tangent, fitted));
        }
    }
    if (push.over != nullptr)
    {
        float3x3 to = float3x3(push.over.to[0].xyz, push.over.to[1].xyz, push.over.to[2].xyz);
        float3x3 back = float3x3(push.over.back[0].xyz, push.over.back[1].xyz, push.over.back[2].xyz);
        float3 there = mul(push.over.to, float4(at, 1)), up = normalize(mul(to, normal));
        // A roof in the same shape stays where it is.
        float much = there.z < push.over.soft.below ? takes(up) : 0;
        push.over.takes[point] = much;
        Give give = push.over.soft.read(there.xy / push.over.soft.cell);
        if (much > 0 && (give.high != 0 || any(give.slope != 0)))
        {
            at += mul(back, float3(0, 0, give.high * much));
            normal = normalize(mul(back, tilted(up, give.slope * much)));
            tangent = squared(tangent, normal);
        }
    }
    if (push.press != nullptr)
    {
        // Cores follow the same bones, and go along with whatever else moved the skin.
        float tucked = push.tuck != nullptr ? float(push.tuck[point]) / 255.0 * TUCK : 0;
        float3 core = push.press.cores != nullptr ? mul(place, float4(push.press.cores[point], 1)) + (at - carried) : at + normal * (tucked - CORE);
        if (push.press.posed != nullptr) push.press.posed[point] = core;
        press_back(push.press, core, push.tuck != nullptr ? saturate(float(push.tuck[point]) / 64.0) : 0, tucked, at, normal, tangent);
    }
    push.out_points[point] = at;
    push.out_frames[point] = uint2(fold(normal), (fold(tangent) & ~1u) | (frame.y & 1));
}
