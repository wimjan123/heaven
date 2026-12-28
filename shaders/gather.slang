// For every pixel: what is it made of, where was it in the last picture, and what the resolve wants to know about it.
import table;
import frame;
import look;
import corner;
import surface;
import looks.veil;
import kinds;
import light;
import trace;
import hair;
import powder;

struct Push { Frame *frame; }
[[vk::push_constant]] Push push;

// Where this was in the last picture, in pixels from where it is now. What lay behind the camera then was nowhere in it, and
// a step out of the picture tells the network so.
float2 moved(Frame *frame, float3 at, float3 old)
{
    if (frame.pace > 1) old = at + (old - at) * frame.pace;
    float3 is = frame.now.see(at), was = frame.before.see(old);
    if (!(was.z > frame.before.near)) return 2.0 * frame.size;
    return clamp((was.xy - is.xy) * frame.size, -2.0 * float2(frame.size), 2.0 * float2(frame.size));
}

// Between these, in metres, cloth goes from lying on what is under it, with one light for both, to hanging in front of it with its
// own. veils.slang lays that over the picture.
static const float2 LOOSE = float2(0.008, 0.035);
// Skin may come this far through what lies on it. visible.slang draws such cloth so much closer. A finger is thicker than this, so
// cloth never shows on a hand in front of it.
static const float THROUGH = 0.009;
// Sheets of cloth that one sees through behind each other.
static const uint SHEETS = 3;

// Where the ray of a pixel meets the triangle that was drawn there, and not the depth that was drawn, which is too coarse for this.
Hit meet(Frame *frame, uint2 seen, float3 ray, out float far)
{
    Hit hit = { seen.x >> 8, seen.x & 255, seen.y - 1, float2(0) };
    Thing *thing = &frame.things[hit.thing];
    hit.triangle |= DRAWN;
    uint3 index = corners_of(thing, hit);
    float3 a = mul(thing.place, float4(point_of(thing, index.x), 1)), b = mul(thing.place, float4(point_of(thing, index.y), 1)), c = mul(thing.place, float4(point_of(thing, index.z), 1));
    float3 e = b - a, f = c - a, from = frame.now.eye - a;
    float3 p = cross(ray, f), q = cross(from, e);
    float whole = dot(e, p);
    float over = abs(whole) > 1e-20 ? 1.0 / whole : 0.0;
    hit.inside = saturate(float2(dot(from, p), dot(ray, q)) * over);
    if (hit.inside.x + hit.inside.y > 1) hit.inside /= hit.inside.x + hit.inside.y;
    far = dot(f, q) * over;
    return hit;
}

// Two surfaces that lie on each other, as one: `share` of the upper one, and the rest of the lower one.
Surface mixed(Surface lower, Surface upper, float share)
{
    Surface it = lower;
    // Skin stays skin up to where nearly nothing of it shows, and lets light through as far as it is bare.
    if (lower.model != SKIN || share > 0.97) { it.model = PLAIN; it.scatter = 0; it.along = upper.along; }
    // Under a third of cloth its light does not travel to be seen, and at the step between two sheets it would leave a red line.
    else it.scatter = lower.scatter * saturate(1.0 - 3.0 * share);
    it.normal = normalize(lerp(lower.normal, upper.normal, share));
    it.color = lerp(lower.color, upper.color, share);
    it.glow = lower.glow * (1.0 - share);
    it.rough = lerp(lower.rough, upper.rough, share);
    it.metal = lerp(lower.metal, upper.metal, share);
    it.specular = lerp(lower.specular, upper.specular, share);
    it.fuzz = lerp(lower.fuzz, upper.fuzz, share);
    it.coat = lower.coat * (1.0 - share);
    it.occlusion = lerp(lower.occlusion, upper.occlusion, share);
    it.through = lerp(lower.through, upper.through, share);
    return it;
}

// In the place of the cloth that was drawn, for veils.slang.
uint2 hang_up(float4 color, float4 way)
{
    if (color.a < 0.002) return 0;
    uint3 bytes = uint3(round(sqrt(saturate(color.rgb / color.a)) * 255.0));
    uint facing = fold(normalize(way.xyz));
    return uint2(bytes.r | bytes.g << 8 | bytes.b << 16 | max(uint(round(color.a * 255.0)), 1u) << 24, packHalf2x16(float2(way.w / color.a, 0)) | (facing >> 8 & 255) << 16 | (facing >> 24) << 24);
}

void nothing(Frame *frame, uint2 pixel, float3 ray)
{
    // The sky stands still far away.
    written_numbers[frame.surface_out][pixel] = 0;
    images[frame.far_out][pixel] = 0;
    images[frame.normal_out][pixel] = float4(-normalize(ray), 0);
    images[frame.diffuse_out][pixel] = 0;
    images[frame.specular_out][pixel] = 0;
    images[frame.motion_out][pixel] = float4(moved(frame, frame.now.eye + ray * 1e5, frame.now.eye + ray * 1e5), 0, 0);
}

[shader("compute")]
[numthreads(8, 8, 1)]
void gather(uint3 id : SV_DispatchThreadID)
{
    Frame *frame = push.frame;
    uint2 pixel = id.xy;
    if (any(pixel >= frame.size)) return;
    uint2 seen = numbers[frame.visible][pixel].xy;
    uint2 veil = frame.veil == NONE ? uint2(0) : numbers[frame.veil][pixel].xy;
    float2 uv = (float2(pixel) + 0.5 + frame.now.jitter * frame.size) / frame.size;
    float3 ray = frame.now.ray(uv);
    if (seen.y == 0 && veil.y == 0) { nothing(frame, pixel, ray); return; }
    // What hides everything behind it, or nothing when that is the sky.
    bool empty = seen.y == 0;
    Hit hit = { 0, 0, 0, float2(0) };
    Thing *thing = &frame.things[seen.x >> 8];
    wishes = frame.wishes_at(pixel);
    float3 old = 0;
    float far = 1e5;
    Spot spot = {};
    if (!empty)
    {
        saw(wishes, thing);
        if ((thing.flags & HAIR) != 0)
        {
            hit = { seen.x >> 8, seen.x & 255, seen.y - 1, float2(0) };
            spot = strand_spot(frame, hit.thing, hit.triangle, ray, old, far);
        }
        else
        {
            hit = meet(frame, seen, ray, far);
            spot = spot_of(frame, hit, frame.now.eye, far * frame.spread, old);
        }
    }
    float3 way = normalize(ray);
    // Cloth in front of it that one sees through, from the front to the back.
    Hit sheets[SHEETS] = {};
    float sheet_far[SHEETS] = {};
    uint count = 0;
    if (veil.y != 0)
    {
        sheets[0] = meet(frame, veil, ray, sheet_far[0]);
        count = 1;
        float long = length(ray);
        // Always, also when the first one nearly touches the skin: a skirt on her thigh still has her tights under it.
        while (count < SHEETS)
        {
            float from = sheet_far[count - 1] * long + 0.0001, distance;
            if (!next_veil(frame, frame.now.eye + way * from, way, min(far * long, 100.0) - from + THROUGH, sheets[count - 1].thing, sheets[count], distance)) break;
            sheet_far[count] = (from + distance) / long;
            count++;
        }
    }
    Dice dice = Dice.roll(pixel, frame.number, 3);
    bool is_film = !empty && (material_of(frame, hit).flags & FILM) != 0;
    // Cloth keeps light from whoever wears it, and evenly. On the floor behind it its shadow falls as any other does.
    bool hers = !empty && (thing.flags & PERSON) != 0;
    bool found_under = false, based = empty;
    // What hangs in front, all of it as one: its colour and its share, which way it faces and how far away it is.
    float4 hung = 0, hung_way = 0;
    float2 hung_moved = 0;
    Hit cur = hit;
    Spot cur_spot = spot;
    float3 cur_old = old;
    float cur_far = far;
    Lie lie = {};
    if (empty)
    {
        count--;
        cur = sheets[count];
        cur_far = sheet_far[count];
        cur_spot = spot_of(frame, cur, frame.now.eye, cur_far * frame.spread, cur_old);
        lie = lie_of(frame, cur, cur_spot.view, cur_far * frame.spread);
        cur_spot.uv1 = lie.at;
        spot = cur_spot;
    }
    Surface surface = Surface.of(spot);
    Surface film_top = surface;
    float changed = 0;
    // One surface_of call site keeps the compiler and driver from duplicating every look.
    for (uint layer = 0; layer < 5 + SHEETS; layer++)
    {
        Surface it = surface_of(frame, cur, cur_spot);
        if (hers && layer == 0 && frame.powder > 0) it = powdered(frame, it, cur_spot, (thing.flags & HAIR) != 0);
        bool earlier;
        Material *previous = previous_paint(frame, cur, earlier);
        if (previous != nullptr)
        {
            Surface prior = surface_at(previous, cur_spot);
            // The same snow lies on both.
            if (hers && layer == 0 && frame.powder > 0) prior = powdered(frame, prior, cur_spot, (thing.flags & HAIR) != 0);
            float3 step = max(abs(it.color - prior.color), abs(it.glow - prior.glow) * frame.exposure);
            float amount = max(step.x, max(step.y, step.z));
            if (any(pack(it).xzw != pack(prior).xzw) || it.rough != prior.rough) amount = 1;
            // Up to 1 for a change in this picture and above that for an earlier one, also after this is rounded to 16 bits.
            amount = min(amount, 1);
            if (amount > 0.0005 && earlier) amount = 1 + max(amount, 0.002);
            changed = max(changed, amount);
        }
        if (!based)
        {
            if (layer == 0)
            {
                surface = it;
                film_top = it;
            }
            else if (!found_under || it.model == EYE)
            {
                surface = it;
                found_under = true;
            }
            if (is_film && !(found_under && surface.model == EYE) && layer < 4)
            {
                float deeper;
                // Water has no colour of its own, and the inside of a lid may lie in front of the eyeball.
                if (closest(frame, cur_spot.at + way * 1e-5, way, layer == 0 ? 0.05 : 0.0025, dice, cur, deeper))
                {
                    float3 unused;
                    cur_spot = spot_of(frame, cur, frame.now.eye, far * frame.spread, unused);
                    continue;
                }
            }
            based = true;
            if (is_film && found_under)
            {
                surface.normal = film_top.normal;
                surface.rough = film_top.rough;
                surface.specular = film_top.specular;
                surface.occlusion = 1;
            }
        }
        else
        {
            Veil *cloth = veil_of(frame, cur);
            float gap = (far - cur_far) * length(ray);
            // Behind what hides it there is no cloth, unless that is skin that came a hair through it.
            if (gap > 0 || surface.model == SKIN)
            {
                lie.facing = saturate(dot(cur_spot.normal, cur_spot.view));
                float share = cloth.cover(lie);
                // Hair and eyes have a light of their own.
                float apart = empty || surface.model == STRAND || surface.model == EYE ? 1.0 : smoothstep(LOOSE.x, LOOSE.y, gap);
                float on = share * (1.0 - apart), before_it = 1.0 - (1.0 - share) / max(1.0 - on, 1e-3);
                if (hers) { float3 left = cloth.under(lie); surface.color *= left; surface.glow *= left; }
                if (apart < 1) surface = mixed(surface, it, on);
                if (before_it > 0)
                {
                    hung = lerp(hung, float4(it.color, 1), before_it);
                    hung_way = lerp(hung_way, float4(it.normal, cur_far), before_it);
                    if (before_it > 0.35) hung_moved = moved(frame, cur_spot.at, cur_old);
                }
            }
        }
        if (count == 0) break;
        count--;
        cur = sheets[count];
        cur_far = sheet_far[count];
        cur_spot = spot_of(frame, cur, frame.now.eye, cur_far * frame.spread, cur_old);
        lie = lie_of(frame, cur, cur_spot.view, cur_far * frame.spread);
        cur_spot.uv1 = lie.at;
    }
    if (veil.y != 0)
    {
        uint2 told = hang_up(hung, hung_way);
        if (hers) told.y |= UNDER_THIN;
        written_numbers[frame.veil_out][pixel] = uint4(told, 0, 0);
        if (empty)
        {
            nothing(frame, pixel, ray);
            if (changed > 0) images[frame.diffuse_out][pixel].a = 1 + changed;
            return;
        }
    }

    float3 is = frame.now.see(spot.at);
    written_numbers[frame.surface_out][pixel] = pack(surface);
    images[frame.far_out][pixel] = float4(is.z, surface.model == STRAND ? 1 : 0, 0, 0);
#ifdef SPLIT
    images[frame.motion_out][pixel] = float4(moved(frame, spot.at, old), 0, 0);
#else
    // The network follows what fills most of the pixel.
    images[frame.motion_out][pixel] = float4(any(hung_moved != 0) ? hung_moved : moved(frame, spot.at, old), 0, 0);
#endif
    images[frame.normal_out][pixel] = float4(surface.normal, surface.rough);
    float3 mirror = mirror_share(f0_of(surface), surface.rough, saturate(dot(surface.normal, spot.view)));
    float3 matte = surface.model == STRAND ? surface.color : diffuse_of(surface);
#ifndef SPLIT
    matte = matte * (1.0 - hung.a) + hung.rgb;
#endif
    // Alpha carries repaint coverage through shade to the reconstruction filter.
    images[frame.diffuse_out][pixel] = float4(matte, 1 + changed);
#ifdef SPLIT
    // How far away this spot was in the last picture. Our own way finds somebody back by it who walks towards the lens.
    images[frame.specular_out][pixel] = float4(surface.model == STRAND ? 0.3 : mirror, frame.before.see(old).z);
#else
    images[frame.specular_out][pixel] = float4(surface.model == STRAND ? 0.3 : mirror, 1);
#endif
    images[frame.color_out][pixel] = float4(surface.glow * frame.exposure, 1);
}
