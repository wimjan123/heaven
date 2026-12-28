// Light for every pixel: one question to one lamp, and one ray to see what the rest of the room gives back.
import table;
import frame;
import look;
import corner;
import surface;
import light;
import trace;
import lamp;
import cells;
import haze;
import hair;
import air;
import bounce;

struct Push { Frame *frame; }
[[vk::push_constant]] Push push;

// SPLIT keeps what is matte apart from what mirrors, without the colour of the surface, for a card that settles the picture
// without the network. See own.slang.
#ifdef SPLIT
#define SHINE shine_light
#else
#define SHINE light
#endif

// How far over an eye a lid still counts, in metres, and how much light is left under it.
static const float LID = 0.008;
static const float UNDER_LID = 0.3;

float3 tame(float3 light)
{
    float peak = max(light.r, max(light.g, light.b));
    return !(peak >= 0) ? 0 : light * (peak > 200.0 ? 200.0 / peak : 1.0);
}

float3 tame_way(float3 way) { return any(isnan(way)) ? 0 : clamp(way, -2e4, 2e4); }

[shader("compute")]
[numthreads(8, 8, 1)]
void shade(uint3 id : SV_DispatchThreadID)
{
    Frame *frame = push.frame;
    uint2 pixel = id.xy;
    if (any(pixel >= frame.size)) return;
    notes = frame.wishes_at(pixel);
    float far = textures[frame.far][pixel].r;
    float2 uv = (float2(pixel) + 0.5 + frame.now.jitter * frame.size) / frame.size;
    float3 ray = frame.now.ray(uv);
    if (far <= 0)
    {
        Dice dice = Dice.roll(pixel, frame.number, 3);
        float left;
        float3 air = hang(frame, (Haze *)frame.hazes, frame.haze_count, frame.now.eye, normalize(ray), 1e4, dice, left);
        images[frame.color_out][pixel] = float4((through_air(frame, sky_along(frame, normalize(ray), frame.spread), frame.now.eye, normalize(ray), 1e4) * left + air) * frame.exposure, 0);
        images[frame.distance_out][pixel] = 65504;
#ifdef SPLIT
        images[frame.matte_out][pixel] = 0;
        images[frame.shine_out][pixel] = 0;
        // The mist in front of the sky is in `color_out` already.
        if (frame.haze_count > 0) images[frame.air_out][pixel] = float4(0, 0, 0, 1);
        images[frame.way_out][pixel] = 0;
        images[frame.gleam_out][pixel] = 0;
#endif
        return;
    }
    Dice dice = Dice.roll(pixel, frame.number, 1);
    meets_thin = frame.veil == NONE || (numbers[frame.veil][pixel].y & UNDER_THIN) == 0;
    Surface surface = unpack(numbers[frame.surface][pixel]);
    float3 at = frame.now.eye + ray * far;
    float3 view = -normalize(ray);
    float nv = saturate(dot(surface.normal, view));
    Thing *thing = &frame.things[numbers[frame.visible][pixel].x >> 8];
    bool person = (thing.flags & PERSON) != 0;
    // What rays meet and what was drawn may each lie a little beside the true shape.
    float loose = (thing.flags & BLOCK) != 0 ? thing.loose + far * frame.loose : 0;

    float3 light = 0;
#ifdef SPLIT
    // Where matte light comes from, each direction as heavy as it is bright.
    float3 shine_light = 0, way = 0, gleam = 0;
#endif
    float3 flat = surface.normal;
    Surface under = surface;
    float3 under_at = at;
    float3 bleed = 1;
    // A face close by is what people look at, so it asks more often. Whoever is further away gets by with one question, and so
    // does skin so close that its light spreads over dozens of pixels anyway.
    float wide = far * frame.spread;
    // Every pixel of hair shows another strand each time, so the network has less to go by and gets one more answer.
    uint tries = surface.model == STRAND ? 2 : surface.model == EYE && wide < 0.0008 ? 3 : surface.model == SKIN && wide < 0.0008 && wide > 0.00013 ? 2 : 1;
    bool smooth = surface.rough < 0.16 && surface.coat < 0.05 && surface.model != STRAND;
    for (uint again = 0; again < tries; again++)
    {
        bool is_skin = surface.model == SKIN;
        if (is_skin) wander(frame, surface, at, dice, under, under_at, bleed);
        Surface q_surf = is_skin ? under : surface;
        float3 q_at = is_skin ? under_at : at;
        float3 q_flat = is_skin ? under.normal : flat;
        bool q_matte_only = is_skin ? true : smooth;
        Answer it = lamp_light(frame, q_surf, q_at, q_flat, view, person, q_matte_only, dice, is_skin ? 0 : loose);
        if (surface.model == EYE)
        {
            // Lids and lashes hang closely over an eye and keep light away from it that no single lamp tells about.
            float3 out = around(flat, dice.pair());
            if (blocked(frame, lift(at, flat, out), out, LID, SHADOWS, dice)) it.matte *= UNDER_LID;
        }
        float3 matte = is_skin ? it.matte * bleed : it.matte;
        light += matte;
#ifdef SPLIT
        if (any(matte > 0)) way += lamp_way * luminance(matte / max(diffuse_of(surface), LEAST_COLOR));
#endif
        if (!is_skin || again == 0)
        {
            float mult = is_skin ? float(tries) : 1.0;
            if (smooth) SHINE += mult * glint(frame, surface, at, flat, view, person, dice, is_skin ? 0 : loose);
            else if (is_skin)
            {
                SHINE += mult * lamp_light(frame, surface, at, flat, view, person, false, dice).mirror;
#ifdef SPLIT
                gleam = lamp_way * luminance(shine_light);
#endif
            }
            else
            {
                SHINE += it.mirror;
#ifdef SPLIT
                gleam += lamp_way * luminance(it.mirror);
#endif
            }
        }
    }
    light /= tries;
#ifdef SPLIT
    shine_light /= tries;
    way /= tries;
    gleam /= tries;
#endif
    if (surface.model == SKIN && surface.scatter > 0 && frame.lamp_count > 0 && dice.next() < 0.5) light += 2.0 * through_skin(frame, surface, at, flat, dice);

    float seen_far = 65504;
    if ((frame.flags & NO_BOUNCE) == 0)
    {
        // Every kind of surface first picks its ray, and then they all look along it together. That keeps the card's threads in step.
        float3 from = at, off = flat, out = 0, weight = 0;
        float spread = 0.1;
        bool mirrored = false;
        if (surface.model == STRAND)
        {
            // Light reaches a strand from all around, dimmed by the hair on its way.
            float z = dice.next() * 2.0 - 1.0, phi = 2.0 * PI * dice.next(), r = sqrt(1.0 - z * z);
            out = float3(r * cos(phi), r * sin(phi), z);
            Answer it = strand(surface, view, out, strands_between(frame, at, out, 1e4, 0.4, dice), 0.25);
            weight = (it.matte + it.mirror) * (4.0 * PI);
        }
        else
        {
            float3 f0 = f0_of(surface);
            float3 mirror = mirror_share(f0, surface.rough, nv);
            float3 matte_share = diffuse_of(surface) * (1.0 - mirror);
            float m = luminance(mirror), d = luminance(matte_share);
#ifdef SPLIT
            // Our own way cannot guess a picture in wet stone out of one pixel in ten.
            float chance = d < 1e-4 ? 1.0 : clamp(m / max(m + d, 1e-4), 0.25, 0.75);
#else
            float chance = d < 1e-4 ? 1.0 : clamp(m / max(m + d, 1e-4), 0.1, 0.95);
#endif
            mirrored = dice.next() < chance;
            if (mirrored)
            {
                float a = square(surface.rough), a2 = max(a * a, 1e-6);
                float3 h = facet(surface.normal, view, a, dice.pair());
                out = reflect(-view, h);
                float nl = dot(surface.normal, out);
                if (nl > 0) weight = fresnel(f0, saturate(dot(view, h))) * (smith(a2, nv, nl) * 2.0 * nl * (nv + sqrt(a2 + (1.0 - a2) * nv * nv))) * (surface.occlusion / chance);
                spread = frame.spread + surface.rough * 0.3;
            }
            else
            {
                off = surface.model == EYE ? surface.along : under.normal;
                from = under_at;
                out = around(off, dice.pair());
                weight = matte_share * bleed * (surface.occlusion / (1.0 - chance));
            }
        }
        // What a storm hides asks less often, and its answer counts for more.
        float worth = saturate(4 * clear_along(frame, frame.now.eye, -view, length(ray) * far));
        if (worth < 1)
        {
            worth = max(worth, 0.1);
            weight = dice.next() < worth ? weight / worth : 0;
        }
        if (any(weight > 0))
        {
            // Known cells are asked again now and then, by whole tiles of the picture at once. One pixel that does so makes its
            // neighbours on the card wait.
            bool learn = learns(frame, pixel);
            float distance;
            float3 back = look_along(frame, lift(from, off, out, loose), out, spread, surface.model != STRAND, learn, dice, distance);
            back = min(back, 100.0 / frame.exposure) * weight;
            if (mirrored)
            {
                SHINE += back;
                seen_far = distance;
#ifdef SPLIT
                gleam += out * luminance(back);
#endif
            }
            else
            {
                if (frame.outside != nullptr && !person) back *= paler(frame.outside, diffuse_of(surface));
                light += back;
#ifdef SPLIT
                way += out * luminance(back / max(diffuse_of(surface), LEAST_COLOR));
#endif
            }
        }
    }
    // Negative alpha distinguishes a changed bounce from a change of the visible paint.
    if (changed_light) images[frame.diffuse_out][pixel].a = -images[frame.diffuse_out][pixel].a;
    float3 before = images[frame.color_out][pixel].rgb;
    float left;
    float3 air = hang(frame, (Haze *)frame.hazes, frame.haze_count, frame.now.eye, -view, length(ray) * far, dice, left);
    images[frame.distance_out][pixel] = seen_far;
#ifdef SPLIT
    // The colour comes back at the end, as sharp as it was. What glows stays in `color_out`.
    images[frame.matte_out][pixel] = float4(tame(light * frame.exposure) / max(images[frame.diffuse_out][pixel].rgb, LEAST_COLOR), 0);
    images[frame.shine_out][pixel] = float4(tame(shine_light * frame.exposure) / max(images[frame.specular_out][pixel].rgb, LEAST_COLOR), seen_far);
    images[frame.way_out][pixel] = float4(tame_way(way * frame.exposure), 0);
    // As bright as mirrored light is after its colour was taken out.
    images[frame.gleam_out][pixel] = float4(tame_way(gleam * frame.exposure * luminance(shine_light / max(images[frame.specular_out][pixel].rgb, LEAST_COLOR)) / max(luminance(shine_light), 1e-9)), 0);
    if (frame.haze_count > 0) images[frame.air_out][pixel] = float4(tame(air * frame.exposure), left);
#else
    light = through_air(frame, before / frame.exposure + light, frame.now.eye, -view, length(ray) * far);
    float3 sum = (light * left + air) * frame.exposure;
    // One wild ray may not light up a corner of the picture.
    images[frame.color_out][pixel] = float4(tame(sum), 1);
#endif
}
