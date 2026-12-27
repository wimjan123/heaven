// Hair: where the strands of a hairstyle are at this moment, and how thick hair lies between two places.
//
// Nothing keeps placed points. Whoever needs one asks for it, now or in the last picture, so a strand costs only its packed form.
import table;
import frame;
import look;

// The bits of a strand in the picture. More strands than this in one group do not fit.
static const uint POINT_BITS = 8;

float3 rotate(float4 turn, float3 at) { return at + 2.0 * cross(turn.xyz, cross(turn.xyz, at) + turn.w * at); }

// A place on a triangle of skin, and which way the skin looks there. The directions come from the bones and run smoothly over the
// skin, while a small triangle at the edge of a lid may twist in any way when the lid folds.
struct Seat
{
    float3 at;
    float3x3 turn;

    static Seat of(float3 *points, uint2 *frames, uint3 index, float2 inside, float3x4 stands)
    {
        float3 a = points[index.x], b = points[index.y], c = points[index.z];
        uint2 fa = frames[index.x], fb = frames[index.y], fc = frames[index.z];
        float3 normal = unfold(fa.x) + (unfold(fb.x) - unfold(fa.x)) * inside.x + (unfold(fc.x) - unfold(fa.x)) * inside.y;
        float3 along = unfold(fa.y) + (unfold(fb.y) - unfold(fa.y)) * inside.x + (unfold(fc.y) - unfold(fa.y)) * inside.y;
        float3x3 way = float3x3(stands[0].xyz, stands[1].xyz, stands[2].xyz);
        float3 z = normalize(mul(way, normal)), x = mul(way, along), other;
        x -= z * dot(z, x);
        if (dot(x, x) > 1e-10) x = normalize(x); else across(z, x, other);
        float3 y = cross(z, x);
        Seat seat;
        seat.at = mul(stands, float4(a + (b - a) * inside.x + (c - a) * inside.y, 1));
        seat.turn = float3x3(float3(x.x, y.x, z.x), float3(x.y, y.y, z.y), float3(x.z, y.z, z.z));
        return seat;
    }
}

// How a strand hangs on what it grows from. Worked out once for all of its points.
struct Hang
{
    float3x4 place;
    bool swings;

    static Hang of(Frame *frame, Thing *thing, Strand strand, bool before)
    {
        Hairdo *hair = thing.hair;
        Hang hang;
        hang.place = before ? thing.before : thing.place;
        hang.swings = hair.now != nullptr && any(strand.shares != 0);
        if (hair.skin != NONE && strand.triangle != NONE)
        {
            Thing *skin = &frame.things[hair.skin];
            uint *corners = &hair.skin_indices[strand.triangle * 3];
            uint3 index = uint3(corners[0], corners[1], corners[2]);
            float2 inside = float2(strand.place) / 65535.0;
            static const float3x4 still = float3x4(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0);
            Seat rest = Seat::of(hair.skin_rest, hair.skin_frames, index, inside, still);
            // Nobody keeps which way the skin looked in the last picture. That it hardly changed is good enough for motion.
            Seat now = Seat::of(before ? skin.old_points : skin.points, skin.frames, index, inside, before ? skin.before : skin.place);
            float3x3 turn = mul(now.turn, transpose(rest.turn));
            float3 at = now.at - mul(turn, rest.at);
            hang.place = float3x4(float4(turn[0], at.x), float4(turn[1], at.y), float4(turn[2], at.z));
        }
        return hang;
    }
}

float3 place_point(Hairdo *hair, Strand strand, StrandPoint point, Hang hang, bool before)
{
    float3 at = strand.root + float3(point.step) * (strand.span / 32767.0);
    if (!hang.swings) return mul(hang.place, float4(at, 1));
    GuidePoint *guides = before ? hair.old : hair.now;
    float along = float(point.along) / 255.0 * float(hair.each - 1);
    uint low = min(uint(along), hair.each - 2);
    float share = along - float(low);
    float3 sum = 0;
    for (uint i = 0; i < 3; i++)
    {
        if (strand.shares[i] == 0) continue;
        uint index = uint(strand.guides[i]) * hair.each + low;
        float3 rest = lerp(hair.rest[index], hair.rest[index + 1], share);
        GuidePoint a = guides[index], b = guides[index + 1];
        float4 turn = normalize(lerp(a.turn, dot(a.turn, b.turn) < 0 ? -b.turn : b.turn, share));
        sum += (lerp(a.at.xyz, b.at.xyz, share) + rotate(turn, at - rest)) * (float(strand.shares[i]) / 255.0);
    }
    return sum;
}

float width_at(Hairdo *hair, Strand strand, StrandPoint point)
{
    // Short hair was never cut, so a brow and a lash end in a point.
    float along = float(point.along) / 255.0, point_out = strand.triangle != NONE ? 1.0 - 0.8 * along * along : 1.0;
    return point_out * hair.width * (float(point.width) / 255.0) * lerp(hair.root_width, hair.tip_width, float(point.along) / 255.0);
}

// Numbers that stay with a strand, for differences between neighbours.
float4 chances(uint seed)
{
    Dice dice;
    dice.state = seed * 2654435761u + 7u;
    dice.whole();
    float4 out;
    out.x = dice.next(); out.y = dice.next(); out.z = dice.next(); out.w = dice.next();
    return out;
}

// The place on a strand that a pixel sees.
Spot strand_spot(Frame *frame, uint thing_index, uint what, float3 ray, out float3 old, out float far)
{
    Thing *thing = &frame.things[thing_index];
    Hairdo *hair = thing.hair;
    Strand strand = hair.strands[hair.first + (what >> POINT_BITS)];
    uint number = what & ((1u << POINT_BITS) - 1);
    StrandPoint *points = &hair.points[strand.first];
    Hang hang = Hang::of(frame, thing, strand, false);
    float3 a = place_point(hair, strand, points[number], hang, false), b = place_point(hair, strand, points[number + 1], hang, false);
    // Where the strand passes closest to the ray.
    float3 e = b - a, from = a - frame.now.eye;
    float3 across_ray = from - ray * (dot(from, ray) / dot(ray, ray)), e_flat = e - ray * (dot(e, ray) / dot(ray, ray));
    float share = saturate(-dot(across_ray, e_flat) / max(dot(e_flat, e_flat), 1e-14));

    Hang was = Hang::of(frame, thing, strand, true);
    old = lerp(place_point(hair, strand, points[number], was, true), place_point(hair, strand, points[number + 1], was, true), share);

    // The direction runs smoothly through the corners, or every segment would shine by itself.
    float3 along = normalize(e);
    if (share < 0.5 && number > 0) along = normalize(along + normalize(a - place_point(hair, strand, points[number - 1], hang, false)) * (0.5 - share));
    else if (share >= 0.5 && number + 2 < strand.count) along = normalize(along + normalize(place_point(hair, strand, points[number + 2], hang, false) - b) * (share - 0.5));

    Spot spot;
    spot.gives = false;
    spot.high = spot.packed = spot.lean = 0;
    spot.at = a + e * share;
    far = max(dot(spot.at - frame.now.eye, frame.now.ahead), frame.now.near);
    spot.local = strand.root;
    spot.view = -normalize(ray);
    spot.tangent = along;
    float3 out_of = spot.view - along * dot(spot.view, along);
    spot.normal = dot(out_of, out_of) > 1e-6 ? normalize(out_of) : spot.view;
    spot.bitangent = cross(spot.normal, along);
    spot.flat = spot.normal;
    spot.uv = float2(float(strand.seed) / 65535.0, lerp(float(points[number].along), float(points[number + 1].along), share) / 255.0);
    spot.uv1 = float2(strand.root_uv) / 65535.0;
    spot.color = chances(strand.seed);
    spot.across = spot.bitangent * (far * frame.spread);
    spot.down = along * (far * frame.spread);
    spot.uv_across = 0;
    spot.uv_down = 0;
    spot.seconds = frame.seconds;
    spot.outside = nullptr;
    spot.near = true;
    return spot;
}

// Some strand of a lock, for a ray that only needs to know its colour. It lies across the view.
Spot lock_spot(float3 at, float3 view, inout Dice dice)
{
    Spot spot;
    spot.gives = false;
    spot.high = spot.packed = spot.lean = 0;
    spot.at = at;
    spot.local = at;
    spot.view = view;
    spot.normal = view;
    spot.flat = view;
    across(view, spot.tangent, spot.bitangent);
    spot.uv = float2(dice.next(), 0.5);
    spot.uv1 = 0.5;
    spot.color = float4(dice.next(), dice.next(), 0.5, dice.next());
    spot.across = 0;
    spot.down = 0;
    spot.uv_across = 0;
    spot.uv_down = 0;
    spot.seconds = 0;
    spot.outside = nullptr;
    spot.near = false;
    return spot;
}

// ---- how thick it lies ----

// Count the strands on the way, and stop where there are `enough` of them. `skip` is where it begins to count, in cells.
float count_strands(Frame *frame, float3 from, float3 to_unit, float far, float skip, float enough, inout Dice dice, out float where, out uint which)
{
    float sum = 0;
    where = far;
    which = NONE;
    for (uint i = 0; i < frame.head_count; i++)
    {
        Head head = frame.heads[i];
        float3 size = float3(head.cells) * head.cell;
        float3 over = 1.0 / select(abs(to_unit) < 1e-7, 1e-7, to_unit);
        float3 a = (head.low - from) * over, b = (head.low + size - from) * over;
        float3 low = min(a, b), high = max(a, b);
        float in = max(max(low.x, max(low.y, low.z)), head.cell * skip), out = min(min(high.x, min(high.y, high.z)), far);
        if (in >= out) continue;
        // Steps grow with the way, because what is far away only throws a soft shadow.
        // Only hair itself shows a shadow as fine as the cells. On a wall or a cheek the lamp is wider than that.
        float step = skip < 1.0 ? head.cell * 1.2 : max(head.cell * 2.0, 0.008), t = in + step * dice.next();
        for (uint n = 0; n < 24 && t < out && sum < enough; n++)
        {
            float3 uv = (from + to_unit * t - head.low) / size;
            sum += volumes[NonUniformResourceIndex(head.volume)].SampleLevel(samplers[CLAMP], uv, 0).r * (step / head.cell);
            if (sum >= enough) { where = t; which = i; }
            step *= 1.3;
            t += step;
        }
    }
    return sum;
}

float strands_between(Frame *frame, float3 from, float3 to_unit, float far, float skip, inout Dice dice)
{
    float where;
    uint which;
    return count_strands(frame, from, to_unit, far, skip, 24.0, dice, where, which);
}
