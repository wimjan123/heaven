// Which lamp to ask, and what it says.
import table;
import frame;
import look;
import light;
import trace;

// How bright a lamp is at a place, before anything stands in between. Direction and distance go to its middle.
float3 shine(Lamp lamp, float3 at, out float3 to_unit, out float distance)
{
    if (lamp.kind == SUN)
    {
        to_unit = -lamp.ahead;
        distance = 1e4;
        return lamp.power;
    }
    float3 there = lamp.at - at;
    float d2 = max(dot(there, there), 1e-6);
    distance = sqrt(d2);
    to_unit = there / distance;
    // It fades to nothing at its reach, so that a lamp two rooms away costs nothing.
    float window = square(saturate(1.0 - square(d2 / square(lamp.reach))));
    float3 light = lamp.power * (window / max(d2, square(lamp.radius) * 0.25 + 1e-4));
    if (lamp.kind == SPOT)
    {
        float cone = saturate((dot(-to_unit, lamp.ahead) - lamp.outer) / max(lamp.inner - lamp.outer, 1e-4));
        light *= cone * cone;
    }
    if (lamp.kind == PANEL) light *= saturate(dot(-to_unit, lamp.ahead));
    return light;
}

// The lists of heaven-render/src/lamps.rs: three grids around the eye, and for each cell where its lamps begin.
struct LampLists
{
    int3 corners[3];
    uint far;
    uint first[3 * 32 * 32 * 16 + 1];
    uint lamps[1];
}

// Two stretches of the list: lamps that reach everywhere, and those of this place.
uint2 lamps_at(LampLists *lists, float3 at)
{
    for (int level = 0; level < 3; level++)
    {
        int3 cell = int3(floor(at / float(4 << (2 * level)))) - lists.corners[level];
        if (any(cell < 0) || any(cell >= int3(32, 32, 16))) continue;
        uint place = level * (32 * 32 * 16) + cell.x + 32 * (cell.y + 32 * cell.z);
        return uint2(lists.first[place], lists.first[place + 1]);
    }
    return uint2(NONE, NONE);
}

// The lamps to ask at a place, by number.
struct LampsHere
{
    LampLists *lists;
    uint count, begin, far;

    static LampsHere of(Frame *frame, float3 at)
    {
        LampsHere here;
        here.lists = (LampLists *)frame.lamp_lists;
        uint2 near = lamps_at(here.lists, at);
        // Outside of all grids, everybody is asked.
        here.far = near.x == NONE ? NONE : here.lists.far;
        here.begin = near.x;
        here.count = near.x == NONE ? frame.lamp_count : here.far + near.y - near.x;
        return here;
    }

    uint lamp(uint n) { return far == NONE ? n : (&lists.lamps[0])[n < far ? n : begin + n - far]; }
}

struct Pick
{
    uint lamp;
    // One over the chance that this lamp was asked, corrected for all others.
    float weight;
}

// Weigh every lamp that reaches this place by what it would give without shadows, and pick one.
Pick pick(Frame *frame, Surface surface, float3 at, float3 view, bool person, bool matte_only, inout Dice dice)
{
    Pick best = { NONE, 0 };
    float total = 0, chosen = 0;
    LampsHere here = LampsHere.of(frame, at);
    for (uint n = 0; n < here.count; n++)
    {
        uint i = here.lamp(n);
        float3 to_unit;
        float distance;
        Lamp lamp = frame.lamps[i];
        if (lamp.people_only != 0 && !person) continue;
        float3 light = shine(lamp, at, to_unit, distance);
        if (all(light <= 0)) continue;
        float worth;
        // Most lamps stand behind the surface.
        if (surface.model == PLAIN && surface.through == 0 && lamp.kind != PANEL && dot(surface.normal, to_unit) * distance < -lamp.radius) continue;
        if (matte_only) worth = luminance(light) * (saturate(dot(surface.normal, to_unit)) + 0.05 + surface.through);
        else
        {
            // A large lamp is seen in a mirror before its middle is.
            Answer it = answer(surface, view, to_unit, saturate(lamp.radius / distance) * 0.5);
            worth = luminance(light * (it.matte + it.mirror * lamp.mirrored)) + luminance(light) * 1e-3;
        }
        total += worth;
        if (dice.next() * total < worth) { best.lamp = i; chosen = worth; }
    }
    best.weight = chosen > 0 ? total / chosen : 0;
    return best;
}

// A point on the side of the lamp that faces us, so that shadows get softer with distance. `share` corrects for a point that
// is closer or turned further away than the middle.
float3 aim(Lamp lamp, float3 at, inout Dice dice, out float distance, out float share)
{
    float2 two = dice.pair();
    share = 1;
    if (lamp.kind == PANEL)
    {
        float3 middle = lamp.at - at;
        // Distant panels cast sharper shadows when sampled across 30% of their width.
        // A nearby panel with a large apparent size keeps its full width.
        float looks = 2.0 * max(length(lamp.across), length(lamp.up)) / max(length(middle), 1e-3);
        float2 part = (two * 2.0 - 1.0) * lerp(0.3, 1.0, smoothstep(0.02, 0.1, looks));
        float3 there = middle + lamp.across * part.x + lamp.up * part.y;
        float d2 = max(dot(there, there), 1e-6), m2 = max(dot(middle, middle), 1e-6);
        distance = sqrt(d2);
        float3 to_unit = there / distance;
        float turned = saturate(dot(-to_unit, lamp.ahead)), straight = max(dot(-middle, lamp.ahead) / sqrt(m2), 1e-3);
        share = min(turned * m2 / (d2 * straight), 50.0);
        return to_unit;
    }
    if (lamp.kind == SUN)
    {
        float3 one, other;
        across(-lamp.ahead, one, other);
        float r = lamp.radius * sqrt(two.x), phi = 2.0 * PI * two.y;
        distance = 1e4;
        return normalize(-lamp.ahead + one * (r * cos(phi)) + other * (r * sin(phi)));
    }
    float3 there = lamp.at - at;
    float d = length(there);
    float3 w = there / max(d, 1e-5), u, v;
    // From inside the bulb every direction is as good.
    float sine2 = saturate(square(lamp.radius) / max(d * d, 1e-8));
    if (sine2 >= 0.999) { distance = d; return w; }
    float cosine = 1.0 - two.x * (1.0 - sqrt(1.0 - sine2));
    float sine = sqrt(saturate(1.0 - cosine * cosine)), phi = 2.0 * PI * two.y;
    across(w, u, v);
    distance = max(d * cosine - sqrt(max(square(lamp.radius) - square(d * sine), 0.0)), 0.0);
    return normalize(u * (sine * cos(phi)) + v * (sine * sin(phi)) + w * cosine);
}
