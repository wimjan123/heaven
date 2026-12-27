// Smoke, steam and breath: where it hangs and how thick. A plume is a row of balls, each with the air that left the source at one
// moment, and what lies between two of them is worked out. A room full of it is a box. There is nothing flat in it, and nothing by
// chance, so it needs no memory of the last picture and cannot leave a trail. heaven-render/src/smoke.rs holds the same structs.
import table;
import frame;
import look;

static const uint NODES = 8;
static const uint ROOM = 1;
static const uint MOVED = 4;
static const uint CASTS = 2;

struct Plume
{
    // What it stays within.
    float3 low;
    uint flags;
    float3 high;
    uint count;
    // Where each ball is and how large.
    float4 balls[NODES];
    // How thick it is there, how many seconds ago that air left, and which share of its life is over.
    float4 lives[NODES];
    float3 color;
    // How much more light goes on than comes back.
    float forward;
    // The box in which its light is remembered, in the world and in the picture of light.
    float3 light_low;
    // Metres of the largest billows in a room, and how many fit in the width of a plume.
    float grain;
    float3 light_size;
    // How far it is torn open, from an even veil to loose rags.
    float torn;
    float3 light_at;
    // How far it curls.
    float turns;
    float3 light_cells;
    float seed;
    // Only for a room: its middle, half of its sides, and how it is turned around Z.
    float3 middle;
    float thick;
    float3 half_size;
    // Metres in which it fades at its sides.
    float edge;
    float2 turned;
    // How far its billows went.
    float3 drift;
    float quick;
    // How much of the lamps of the room and of a beam is seen in it.
    float lamps;
    float beams;
    // How many of its patterns left the source by now.
    float phase;
    // Only for a room: within this many metres of the eye the air is clear, and it closes over as many after that.
    float near;
    // Where its light was remembered before its box moved. Only with MOVED.
    float3 old_low;
    float3 old_size;
    float3 old_at;
}

struct Smoke
{
    Plume *plumes;
    // 64 bits for each tile of the picture: who can be seen there, the nearest first.
    uint2 *tiles;
    // Lamps whose beam is seen in smoke, by number.
    uint *beams;
    uint count, beam_count;
    uint2 tile_count;
    uint noise, light, light_out, way, way_out;
    // How far each beam gets.
    uint reach, reach_out;
    // Half of the picture: what smoke adds up to the nearest and up to the furthest surface around a pixel, and how far those are.
    uint near, near_out, far, far_out, depth, depth_out;
    uint2 size;
    // Who throws a shadow, by number.
    uint casts[8];
    uint cast_count;
}

float4 cloud(Smoke *smoke, float3 at) { return volumes[smoke.noise].SampleLevel(samplers[WRAP], at, 0); }

// How much light it takes away in a metre.
float thick_at(Smoke *smoke, Plume *plume, float3 at)
{
    if ((plume.flags & ROOM) != 0)
    {
        float3 off = at - plume.middle;
        off.xy = float2(dot(off.xy, plume.turned), dot(off.xy, float2(-plume.turned.y, plume.turned.x)));
        float3 inside = saturate((plume.half_size - abs(off)) / plume.edge);
        float share = inside.x * inside.y * inside.z;
        if (share <= 0) return 0;
        share = share * share * (3 - 2 * share);
        // Four billows fit in the picture of clouds.
        float3 there = (at - plume.drift) / (plume.grain * 4) + plume.seed;
        float4 wide = cloud(smoke, there);
        float fine = cloud(smoke, there * 2.7 + (wide.yzw - 0.5) * 0.35 * plume.turns).r;
        float many = wide.r * 0.65 + fine * 0.35;
        return plume.thick * share * lerp(1.0, 2.2 * smoothstep(0.32, 0.72, many), plume.torn);
    }
    // Between two stretches it belongs to both, or a bend would show as an edge.
    float best = 1e9, all = 0;
    float4 ball = 0, life = 0;
    for (uint i = 0; i + 1 < plume.count; i++)
    {
        float4 a = plume.balls[i], b = plume.balls[i + 1];
        float3 along = b.xyz - a.xyz;
        float t = saturate(dot(at - a.xyz, along) / max(dot(along, along), 1e-8));
        float4 here = lerp(a, b, t);
        float3 off = at - here.xyz;
        float d = dot(off, off) / (here.w * here.w), weight = exp2(-10 * min(d, 8.0)) + 1e-20;
        best = min(best, d);
        ball += here * weight;
        life += lerp(plume.lives[i], plume.lives[i + 1], t) * weight;
        all += weight;
    }
    // Curls reach out a little beyond the ball itself.
    if (best > 1.7) return 0;
    ball /= all;
    life /= all;
    float3 off = (at - ball.xyz) / ball.w;
    // The pattern goes along with the air it began in, and spreads with it.
    float3 there = off * plume.grain * 0.125 + float3(plume.seed, plume.seed * 1.7, plume.seed * 2.3 - plume.phase + life.y * plume.quick);
    float4 wide = cloud(smoke, there);
    off += (wide.yzw - 0.5) * (plume.turns * smoothstep(0.0, 0.4, life.z) * 2.4);
    float inside = 1 - dot(off, off);
    if (inside <= 0) return 0;
    // Finer billows are bent by the wide ones, and drawn out into threads along the way they go.
    float3 finer = there * float3(2.6, 2.6, 1.7) + (wide.yzw - 0.5) * 0.7 + life.z * 0.35;
    float fine = cloud(smoke, finer).r, finest = cloud(smoke, finer * 2.3 + (wide.wyz - 0.5) * 0.5).r;
    float many = wide.r * 0.45 + fine * 0.35 + finest * 0.2;
    // Old air is more torn than new.
    float torn = plume.torn * lerp(0.72, 1.0, saturate(life.z * 3.0));
    float share = saturate(inside * 1.3 - torn * (1.9 - 2.9 * many));
    return life.x * share * share * (3 - 2 * share);
}

// The stretch of a view in which there can be any of it. Nothing when the first is not before the second.
float2 stretch(Plume *plume, float3 from, float3 to_unit)
{
    if ((plume.flags & ROOM) != 0)
    {
        float3 off = from - plume.middle;
        off.xy = float2(dot(off.xy, plume.turned), dot(off.xy, float2(-plume.turned.y, plume.turned.x)));
        float3 way = float3(dot(to_unit.xy, plume.turned), dot(to_unit.xy, float2(-plume.turned.y, plume.turned.x)), to_unit.z);
        way = select(abs(way) < 1e-6, 1e-6, way);
        float3 a = (-plume.half_size - off) / way, b = (plume.half_size - off) / way, low = min(a, b), high = max(a, b);
        return float2(max(max(low.x, low.y), max(low.z, 0.0)), min(high.x, min(high.y, high.z)));
    }
    float2 span = float2(1e9, -1e9);
    for (uint i = 0; i + 1 < plume.count; i++)
    {
        float4 a = plume.balls[i], b = plume.balls[i + 1];
        float3 along = b.xyz - a.xyz, off = from - a.xyz;
        float wide = max(a.w, b.w) * 1.3;
        // Where the view comes closest to this stretch.
        float ab = dot(along, to_unit), aa = max(dot(along, along), 1e-8), c = dot(along, off), d = dot(to_unit, off);
        float s = saturate((c - ab * d) / max(aa - ab * ab, 1e-6 * aa));
        float3 side = off - along * s;
        float t = -dot(side, to_unit), gap = dot(side, side) - t * t, more = wide * wide - gap;
        if (more <= 0) continue;
        // Longer when the view runs along it.
        float reach = sqrt(more) + abs(ab) * 0.6;
        span = float2(min(span.x, t - reach), max(span.y, t + reach));
    }
    return float2(max(span.x, 0.0), span.y);
}

// Which share of a lamp comes through the smoke on its way.
float veil(Frame *frame, float3 from, float3 to_unit, float far, inout Dice dice)
{
    Smoke *smoke = (Smoke *)frame.smoke;
    if (smoke == nullptr) return 1;
    float sum = 0;
    for (uint i = 0; i < smoke.cast_count; i++)
    {
        Plume *plume = &smoke.plumes[smoke.casts[i]];
        float2 span = stretch(plume, from, to_unit);
        span.y = min(span.y, far);
        if (span.x >= span.y) continue;
        float at = dice.next();
        for (int n = 0; n < 2; n++) sum += thick_at(smoke, plume, from + to_unit * lerp(span.x, span.y, (float(n) + at) * 0.5)) * (span.y - span.x) * 0.5;
    }
    return exp(-sum);
}
