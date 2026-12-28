// What a lamp gives to a surface, and what a ray brings back from where it lands.
import table;
import frame;
import look;
import corner;
import surface;
import light;
import trace;
import lamp;
import cells;
import hair;
import air;
import kinds;
import smoke;

#ifdef SPLIT
// Where the light of the last `lamp_light` came from, see shade.slang. Nothing sets it when no lamp was chosen.
static float3 lamp_way = float3(0);
#endif

// One lamp, with its shadow.
Answer lamp_light(Frame *frame, Surface surface, float3 at, float3 flat, float3 view, bool person, bool matte_only, inout Dice dice, float loose = 0)
{
    Answer none = { float3(0), float3(0) };
    Pick chosen = pick(frame, surface, at, view, person, matte_only, dice);
    if (chosen.lamp == NONE) return none;
    Lamp lamp = frame.lamps[chosen.lamp];
    float3 middle;
    float distance, share;
    float3 light = shine(lamp, at, middle, distance) * chosen.weight;
    float3 to_unit = aim(lamp, at, dice, distance, share);
    light *= share;
#ifdef SPLIT
    lamp_way = to_unit;
#endif
    // Hair in between dims a lamp instead of hiding it, and hair behind other hair glows.
    float before = lamp.shadow != 0 ? strands_between(frame, at, to_unit, distance, surface.model == STRAND ? 0.4 : 1.0, dice) : 0;
    Answer it = surface.model == STRAND ? strand(surface, view, to_unit, before) : answer(surface, view, to_unit);
    if (surface.model != STRAND) light *= exp(-before);
    if (frame.smoke != nullptr) light *= veil(frame, at, to_unit, distance, dice);
    if (all(it.matte + it.mirror <= 0)) return none;
    if (lamp.shadow != 0 && blocked(frame, lift(at, flat, to_unit, loose), to_unit, distance - max(lamp.housing, 0.002), SHADOWS, dice)) return none;
    it.matte *= light;
    it.mirror *= light * lamp.mirrored;
    return it;
}

// Light that went in at the other side of an ear or a nostril. The way through is measured with a ray.
float3 through_skin(Frame *frame, Surface surface, float3 at, float3 flat, inout Dice dice)
{
    // From the inside only the brightness counts, not where the skin faces.
    uint first = min(uint(dice.next() * frame.lamp_count), frame.lamp_count - 1);
    Lamp lamp = frame.lamps[first];
    float3 middle;
    float distance, share;
    float3 light = shine(lamp, at, middle, distance) * frame.lamp_count;
    float3 to_unit = aim(lamp, at, dice, distance, share);
    light *= share;
    if (all(light <= 0) || dot(flat, to_unit) > 0.0) return 0;
    Hit hit;
    float thick;
    if (!closest(frame, at - flat * 3e-4, to_unit, 0.02, dice, hit, thick)) return 0;
    // Red comes through the furthest. After two centimetres nothing is left. What arrives went a long way and lost less of its
    // other colours than the first millimetre suggests.
    float3 d = surface.scatter * 1e-3 * float3(1.0, 0.55, 0.42);
    float3 left = 0.25 * (exp(-thick / d) + 3.0 * exp(-thick / (3.0 * d)));
    if (all(left < 0.004)) return 0;
    float3 out = at + to_unit * (thick + 5e-4);
    if (lamp.shadow != 0 && blocked(frame, out, to_unit, distance - thick - max(lamp.housing, 0.002), SHADOWS, dice)) return 0;
    // On the far side the light lands about as steep as it leaves here.
    return light * left * surface.color * (saturate(-dot(flat, to_unit)) / PI);
}

// The lamps that a very smooth surface mirrors. Asking a point on a lamp nearly always misses such a narrow mirror, so ask the
// mirror which lamps it shows. That gives the sharp bright spot that makes an eye look alive.
float3 glint(Frame *frame, Surface surface, float3 at, float3 flat, float3 view, bool person, inout Dice dice, float loose = 0)
{
    float a = square(surface.rough), a2 = max(a * a, 1e-6), nv = max(dot(surface.normal, view), 1e-3);
    float3 h = facet(surface.normal, view, a, dice.pair()), out = reflect(-view, h);
    float nl = dot(surface.normal, out);
    if (nl <= 0) return 0;
    float3 seen = 0;
    float furthest = 0;
    LampsHere here = LampsHere.of(frame, at);
    for (uint n = 0; n < here.count; n++)
    {
        Lamp lamp = frame.lamps[here.lamp(n)];
        if ((lamp.people_only != 0 && !person) || lamp.mirrored == 0) continue;
        float3 to_unit;
        float distance;
        float3 light = shine(lamp, at, to_unit, distance);
        if (all(light <= 0) || dot(out, to_unit) < 0.2) continue;
        float size;
        if (lamp.kind == PANEL)
        {
            // Where the mirrored ray meets the plane of the panel.
            float facing = dot(out, lamp.ahead);
            if (facing >= -1e-3) continue;
            float3 off = at + out * (dot(lamp.at - at, lamp.ahead) / facing) - lamp.at;
            if (abs(dot(off, lamp.across)) > dot(lamp.across, lamp.across) || abs(dot(off, lamp.up)) > dot(lamp.up, lamp.up)) continue;
            size = 4.0 * length(lamp.across) * length(lamp.up) * saturate(dot(-to_unit, lamp.ahead)) / square(distance);
        }
        else
        {
            // A bulb of no size would never be met, so it is at least as large as a flame looks.
            float sine = clamp(lamp.kind == SUN ? lamp.radius : lamp.radius / distance, 0.012, 0.95), cosine = sqrt(1.0 - sine * sine);
            if (dot(out, to_unit) < cosine) continue;
            size = 2.0 * PI * (1.0 - cosine);
        }
        seen += light * lamp.mirrored / max(size, 1e-5);
        furthest = max(furthest, distance);
    }
    if (all(seen <= 0)) return 0;
    if (blocked(frame, lift(at, flat, out, loose), out, furthest - 0.002, SHADOWS, dice)) return 0;
    float3 weight = fresnel(f0_of(surface), saturate(dot(view, h))) * (smith(a2, nv, nl) * 2.0 * nl * (nv + sqrt(a2 + (1.0 - a2) * nv * nv)));
    return seen * weight * exp(-strands_between(frame, at, out, furthest, 1.0, dice));
}

// A changed surface may look unchanged to a reflected ray. Only reject light when its source changed.
static bool changed_light = false;

// What a ray brings back from where it lands. `learn` works it out also where the light is known already, so that the memory
// follows what changes.
float3 look_along(Frame *frame, float3 from, float3 to_unit, float spread, bool hair, bool learn, inout Dice dice, out float distance)
{
    Hit hit;
    bool met = closest(frame, from, to_unit, 1e4, dice, hit, distance);
    if (!met) distance = 1e4;
    // A ray lands in hair as often as it would meet a strand there, and sees a soft lock instead of one strand.
    uint head = NONE;
    float where = 0;
    if (hair) count_strands(frame, from, to_unit, distance, 1.0, -log(1.0 - dice.next()), dice, where, head);
    if (!met && head == NONE) return through_air(frame, sky_along(frame, to_unit, spread), from, to_unit, 1e4);

    static const float SEE = 1.0 / 3.0;
    Hit cur_hit = hit;
    Spot cur_spot;
    if (head != NONE)
    {
        distance = where;
        cur_hit = { frame.heads[head].thing, 0, 0, float2(0) };
        cur_spot = lock_spot(from + to_unit * where, -to_unit, dice);
    }
    else
    {
        float3 old;
        cur_spot = spot_of(frame, hit, from, max(distance * spread, 0.002), old);
    }

    Spot spot = cur_spot;
    Surface surface = Surface.of(cur_spot);
    uint slot = NONE;
    bool enough = false;
    float3 told = 0;
    Answer lamp = { float3(0), float3(0) };
    float3 light = 0;
    uint far_slot = NONE;

    // One surface_of call site for hair, first bounce and second bounce keeps all looks from being inlined three times.
    for (uint bounce = 0; bounce < 2; bounce++)
    {
        cur_spot.near = false;
        Surface it = surface_of(frame, cur_hit, cur_spot);
        bool earlier;
        Material *previous = previous_paint(frame, cur_hit, earlier);
        if (previous != nullptr)
        {
            Surface old = surface_at(previous, cur_spot);
            changed_light = changed_light || any(abs(old.color - it.color) > 0.001) || any(abs(old.glow - it.glow) * frame.exposure > 0.001);
        }
        if (bounce == 1)
        {
            light += 1.0 / SEE * unpack_cell_mean(frame.cell_means[far_slot]).rgb * it.color * diffuse_of(surface);
            break;
        }
        surface = it;
        if (head != NONE) surface.rough = 0.6;
        // The shine of the shine is not worth a ray.
        surface.rough = max(surface.rough, 0.4);

        slot = head == NONE ? find_cell(frame, cell_key(frame, spot.at, spot.flat, dice)) : NONE;
        float4 known = slot != NONE ? unpack_cell_mean(frame.cell_means[slot]) : 0;
        // What is known is taken as it is, also close by. Working that out for single pixels takes twice as long for all of their
        // neighbours, and over many pictures it gave the same light within two percent.
        enough = known.w >= 1;
        told = through_air(frame, surface.glow + known.rgb * surface.color, from, to_unit, distance);
        if (enough && !learn) return told;

        lamp = lamp_light(frame, surface, spot.at, spot.flat, spot.view, (frame.things[cur_hit.thing].flags & PERSON) != 0, false, dice);
        light = lamp.matte + lamp.mirror;
        if (head != NONE) return light + sky_along(frame, spot.normal, 1.0) * surface.color;
        // And what lands here from the next surface, which only has to be known already. One ray in three goes to see, and counts
        // three times: the memory averages that out, and these are the most expensive rays of all.
        if (dice.next() >= SEE) break;
        float3 next = around(surface.normal, dice.pair());
        Hit second;
        float further;
        if (closest(frame, lift(spot.at, spot.flat, next), next, 1e4, dice, second, further))
        {
            float3 there = spot.at + next * further;
            float3 unused;
            cur_spot = spot_of(frame, second, spot.at, 0.05, unused);
            far_slot = find_cell(frame, cell_key(frame, there, cur_spot.flat, dice));
            if (far_slot == NONE) break;
            cur_hit = second;
        }
        else
        {
            light += 1.0 / SEE * sky_along(frame, next, 0.5) * diffuse_of(surface);
            break;
        }
    }
    // Cells remember light without the colour of the wall, so that a pattern survives in a mirror. Shine has no part in that
    // colour. Next to a dark coat a white wall would else be told of light that is fifty times as bright.
    teach(frame, slot, (light - lamp.mirror) / max(surface.color, 0.02) + lamp.mirror / max(surface.color, 0.1));
    return enough ? told : through_air(frame, surface.glow + light, from, to_unit, distance);
}

// Skin takes in light at one place and gives it back at another. So look at the light a few millimetres away.
void wander(Frame *frame, Surface surface, float3 at, inout Dice dice, out Surface under, out float3 under_at, out float3 bleed)
{
    under = surface;
    under_at = at;
    bleed = 1;
    // A twentieth of a millimetre is no way at all, and so close by the shape below would only leave the red. Cloth that is painted on
    // skin has such numbers.
    if (surface.scatter < 0.05 || (frame.flags & NO_SKIN) != 0) return;
    // Red travels furthest. The shape is Burley's, 2015: a sharp peak and a long tail.
    float3 d = surface.scatter * 1e-3 * float3(1.0, 0.46, 0.31);
    float2 two = dice.pair();
    float width = two.x < 0.5 ? d.r : two.x < 0.75 ? d.g : d.b;
    two.x = two.x < 0.5 ? two.x * 2.0 : two.x < 0.75 ? two.x * 4.0 - 2.0 : two.x * 4.0 - 3.0;
    // A quarter of the light sits in the peak and the rest in the tail.
    float u = dice.next();
    float r = min(-width * (u < 0.25 ? 1.0 : 3.0) * log(max(1.0 - two.x, 1e-4)), surface.scatter * 0.012);
    float phi = 2.0 * PI * two.y;
    float3 one, other;
    across(surface.normal, one, other);
    float3 place = frame.now.see(at + (one * cos(phi) + other * sin(phi)) * r);
    int2 near = int2((place.xy - frame.now.jitter) * frame.size);
    if (all(near >= 0) && all(near < int2(frame.size)))
    {
        Surface it = unpack(numbers[frame.surface][near]);
        float there = textures[frame.far][near].r;
        float3 there_at = frame.now.eye + frame.now.ray((float2(near) + 0.5 + frame.now.jitter * frame.size) / frame.size) * there;
        float gap = length(there_at - at);
        if (it.model == SKIN && gap < r * 2.0 + 0.004)
        {
            // The place was rounded to a pixel, and for someone far away that is more than the whole step. So the distance that was
            // drawn counts, unless the skin there lies deeper. Without it blue would weigh three times as much as red.
            float3 rr = max(max(gap - 1.5 * there * frame.spread, r), 1e-5);
            float3 profile = (exp(-rr / d) + exp(-rr / (3.0 * d))) / (8.0 * PI * d * rr);
            float chance = dot(profile, float3(0.5, 0.25, 0.25));
            bleed = profile / max(chance, 1e-6);
            it.color = surface.color;
            under = it;
            under_at = there_at;
        }
    }
}

// Whether the rays of this pixel learn. The card works on groups of pixels, and one of them that takes the long way holds up the
// others, so whole tiles go together.
bool learns(Frame *frame, uint2 pixel)
{
    Dice dice = Dice.roll(pixel / 8, frame.number, 11);
    return dice.next() < 0.1;
}
