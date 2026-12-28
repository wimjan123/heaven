// Takes the noise out of a picture on any card. Matte and mirrored light come in apart and without the colour of the surface.
//
// `follow` finds back what each pixel knew in the last picture and adds the new answer to it. `calm` averages with neighbours
// that lie on the same surface, less and less as a pixel knows more. `join` puts the colour back. After that grow.slang
// smooths the edges and makes the picture larger.
import table;
import frame;
import look;
import corner;
import surface;
import air;

// heaven-render/src/own.rs holds the same struct.
struct Own
{
    // The noisy light of this picture.
    uint matte, shine, air, way, gleam;
    uint surface, motion, color, diffuse, specular;
    // What is known about each pixel, from the last picture and for the next one.
    uint guide_old, guide, guide_out;
    uint matte_old, matte_out;
    uint shine_old, shine_out;
    // Where matte and mirrored light come from, and how well the normals that were averaged so far caught it.
    uint way_old, way_out;
    uint gleam_old, gleam_out;
    // First and second moment of matte, then of mirrored light.
    // Light in the air, only while there is mist.
    uint air_old, air_new, air_out;
    uint moments_old, moments, moments_out;
    // The brightness of the last few pictures, to notice when light changes: matte and mirrored. Then how many pictures each knows.
    uint quick_old, quick, quick_out;
    uint lit_out;
}

struct Push
{
    Frame *frame;
    Own *own;
    // For `calm`: what goes in and out, and how far apart the neighbours are.
    uint matte_in, shine_in, way_in, gleam_in, matte_out, shine_out, way_out, gleam_out;
    int step;
    uint last;
}
[[vk::push_constant]] Push push;

// How many pictures count at most.
static const float MOST = 24.0;
static const float QUICK = 3.0;
// How far something may have gone, in metres, before what it knew about its light says nothing any more.
static const float PATH = 0.08;
// Until so many answers later a pixel listens to every neighbour on the same surface.
static const float YOUNG = 10.0;
// No answer is brighter: shade.slang lets 200 through and then takes the colour out.
static const float BRIGHTEST = 200.0 / LEAST_COLOR;
// Everything is kept in half precision, which ends at 65504. So this is as far as a brightness can be squared, with room for `doubt`.
static const float SQUARED = 200.0;

// Normal, distance, roughness, model and owner of a pixel in 8 bytes.
struct Guide
{
    float3 normal;
    float far;
    float rough;
    uint model;
    // Two bits of what it belongs to. Teeth and lips are both skin, but one has nothing to do with the light on the other.
    uint owner;

    static Guide read(uint2 packed)
    {
        Guide it;
        it.normal = unfold(packed.x);
        it.far = asfloat(packed.y & 0xffffff00u);
        it.rough = float(packed.y >> 4 & 15) / 15.0;
        it.owner = packed.y >> 2 & 3;
        it.model = packed.y & 3;
        return it;
    }

    uint2 pack() { return uint2(fold(normal), asuint(far) & 0xffffff00u | uint(round(saturate(rough) * 15.0)) << 4 | (owner & 3) << 2 | model & 3); }

    bool belongs(Guide other) { return model == other.model && (model == STRAND || owner == other.owner); }
}

Guide guide_at(uint picture, int2 pixel) { return Guide.read(numbers[picture][pixel].xy); }

// The thing, and which look it has there. Not its place in the list, because that changes when somebody comes in.
uint owner_of(Frame *frame, uint2 seen)
{
    if (seen.y == 0) return 0;
    Thing *thing = &frame.things[seen.x >> 8];
    if ((thing.flags & (HAIR | BLOCK)) != 0) return thing.id;
    Hit hit = { seen.x >> 8, seen.x & 255, seen.y - 1, float2(0) };
    if ((thing.flags & PATCH) != 0)
    {
        // Ground is one with its patches.
        Patch *patch = (Patch *)thing.block;
        thing = &((Thing *)patch.grounds)[patch.from[corners_of(thing, hit).x] >> SOFT_GROUND];
        if ((thing.flags & BLOCK) != 0) return thing.id;
    }
    // Mixed, so that two looks next to each other on somebody seldom end up with the same two bits.
    uint kind = material_of(frame, hit).kind;
    // The head and the body of somebody are two things, but their skin goes on from one to the other.
    return ((thing.flags & PERSON) != 0 ? 0 : thing.id) + (kind ^ kind >> 2);
}

bool inside(int2 pixel, uint2 size) { return all(pixel >= 0) && all(pixel < int2(size)); }

// What the last picture knew about one place.
struct Known
{
    float4 matte;
    float4 shine;
    float4 way;
    float4 gleam;
    float4 moments;
    float4 quick;
    float weight;

    [mutating] void add(Own *own, int2 pixel, float share)
    {
        matte += textures[own.matte_old][pixel] * share;
        shine += textures[own.shine_old][pixel] * share;
        way += textures[own.way_old][pixel] * share;
        gleam += textures[own.gleam_old][pixel] * share;
        moments += textures[own.moments_old][pixel] * share;
        quick += textures[own.quick_old][pixel] * share;
        weight += share;
    }

    bool sound() { return all(isfinite(matte + shine + way + gleam + moments + quick)); }
}

// Whether an old pixel shows the same surface. `far` is how far away this point was then.
float same(Guide now, Guide old, float far, float slack)
{
    if (old.far <= 0 || !old.belongs(now)) return 0;
    if (abs(old.far - far) > slack) return 0;
    if (now.model == STRAND) return 1;
    // Only the other side of a corner counts. Fine relief looks a little different in every picture, and it is lit anew anyway.
    return smoothstep(-0.4, 0.2, dot(now.normal, old.normal));
}

// The old light between its pixels, sharper than a straight line would make it (Catmull and Rom, 1974). A camera that drifts would
// otherwise smear it a little further in every picture.
float4 crisp(uint picture, float2 at, float2 size)
{
    float2 middle = floor(at - 0.5) + 0.5, f = at - middle;
    float2 w0 = f * (-0.5 + f * (1.0 - 0.5 * f)), w1 = 1.0 + f * f * (-2.5 + 1.5 * f), w2 = f * (0.5 + f * (2.0 - 1.5 * f)), w3 = f * f * (-0.5 + 0.5 * f);
    float2 w12 = w1 + w2, t12 = (middle + w2 / w12) / size, t0 = (middle - 1.0) / size, t3 = (middle + 2.0) / size;
    float4 sum = textures[picture].SampleLevel(samplers[CLAMP], t12, 0) * (w12.x * w12.y);
    sum += textures[picture].SampleLevel(samplers[CLAMP], float2(t12.x, t0.y), 0) * (w12.x * w0.y);
    sum += textures[picture].SampleLevel(samplers[CLAMP], float2(t0.x, t12.y), 0) * (w0.x * w12.y);
    sum += textures[picture].SampleLevel(samplers[CLAMP], float2(t3.x, t12.y), 0) * (w3.x * w12.y);
    sum += textures[picture].SampleLevel(samplers[CLAMP], float2(t12.x, t3.y), 0) * (w12.x * w3.y);
    return sum / (w12.x * w12.y + w12.x * w0.y + w0.x * w12.y + w3.x * w12.y + w12.x * w3.y);
}

Known look_back(Own *own, uint2 size, Guide now, float2 at, float far, float slack)
{
    Known known = (Known)0;
    float2 corner = at - 0.5, part = frac(corner);
    int2 first = int2(floor(corner));
    // A still picture has to stay exactly as sharp as it is.
    {
        float4 low = 1e9, high = -1e9, low_shine = 1e9, high_shine = -1e9;
        float met = 0;
        for (int i = 0; i < 4; i++)
        {
            int2 side = int2(i & 1, i >> 1), pixel = first + side;
            float2 near = select(side == 1, part, 1.0 - part);
            float share = near.x * near.y;
            if (share < 0.001 || !inside(pixel, size)) continue;
            share *= same(now, guide_at(own.guide_old, pixel), far, slack);
            if (share <= 0) continue;
            known.add(own, pixel, share);
            float4 matte = textures[own.matte_old][pixel], shine = textures[own.shine_old][pixel];
            low = min(low, matte); high = max(high, matte);
            low_shine = min(low_shine, shine); high_shine = max(high_shine, shine);
            met += near.x * near.y;
        }
        if (met > 0.98 && known.weight > 0.5)
        {
            known.matte = clamp(crisp(own.matte_old, at, size), low, high) * known.weight;
            known.shine.rgb = clamp(crisp(own.shine_old, at, size), low_shine, high_shine).rgb * known.weight;
        }
        if (known.weight > 0.05) return known;
        known = (Known)0;
    }
    // Every picture another strand stands in front, and between them the skin shows through somewhere else. What a pixel wants to
    // know about hair or skin is then in the pixel beside it.
    int2 middle = int2(floor(at));
    int reach = 2;
    for (int y = -reach; y <= reach; y++) for (int x = -reach; x <= reach; x++)
    {
        int2 pixel = middle + int2(x, y);
        if (!inside(pixel, size)) continue;
        float2 gap = float2(pixel) + 0.5 - at;
        float share = exp(-dot(gap, gap) * 1.0) * same(now, guide_at(own.guide_old, pixel), far, slack);
        if (share > 0) known.add(own, pixel, share);
    }
    return known;
}

// How much a surface catches of light that comes from `way`, against one that faces it. Fine relief is in the normal of every
// picture, but not in light that was averaged over pictures and neighbours. So `join` multiplies by what this pixel catches over
// what the average did.
float catches(float3 normal, float4 way, float bright, uint model)
{
    if (model == EYE || model == STRAND) return 1;
    float size = length(way.xyz), one = saturate(size / max(bright, 1e-5));
    float turn = size > 1e-6 ? dot(normal, way.xyz) / size : 0;
    // Under skin light spreads, so a pore is no hole there.
    turn = model == SKIN ? saturate((turn + 0.6) / 1.6) : saturate(turn);
    return lerp(0.5, turn, one * 0.95) + 0.03;
}

// The same for a mirror: how close the normal is to halfway between the light and the viewer.
float mirrors(float3 normal, float3 view, float4 way, float bright, float rough, uint model)
{
    if (model == EYE || model == STRAND || rough < 0.2) return 1;
    float size = length(way.xyz), one = saturate(size / max(bright, 1e-5));
    if (size < 1e-6) return 1;
    float3 to_unit = way.xyz / size;
    float nh = saturate(dot(normal, normalize(view + to_unit)));
    // Light that comes from several sides makes a wider spot.
    float a = min(rough * rough + (1.0 - one) * 0.5, 1.0), a2 = a * a;
    float spot = square(a2 / (nh * nh * (a2 - 1.0) + 1.0)) * sqrt(saturate(dot(normal, to_unit)));
    return lerp(0.4, spot, one * 0.95) + 0.05;
}

// Red alone hardly counts as bright, but a red spark on a lip is seen by everybody.
float strongest(float3 light) { return max(light.r, max(light.g, light.b)); }

// One answer that is far brighter than all its neighbours would leave a spot for a second.
float without_sparks(uint picture, int2 pixel, uint2 size, float3 light, float normal_times, float usual)
{
    float most = usual;
    for (int y = -1; y <= 1; y++) for (int x = -1; x <= 1; x++)
    {
        if (x == 0 && y == 0) continue;
        most = max(most, strongest(textures[picture][clamp(pixel + int2(x, y), 0, int2(size) - 1)].rgb));
    }
    // Light from one lamp out of many comes in strong and seldom, so this much more is still normal.
    most *= normal_times;
    float bright = strongest(light);
    return bright > most ? most / bright : 1.0;
}

struct Step
{
    float3 light;
    float age;
    float quick;
    float2 moments;
    // How much the old light was changed before the new was added.
    float changed;
}

// Adds one answer to what was known. `raw` is how bright it was before a spark was cut, or the limit would close in on itself.
Step learn(float3 fresh, float raw, float3 old, float age, float2 moments, float quick, float became, float most)
{
    Step out;
    float bright = luminance(fresh);
    out.changed = 1;
    if (age >= QUICK)
    {
        // When the last few pictures say something else than the long memory, the light changed.
        // But no light becomes brighter than the brightest answer.
        out.changed = became * min(BRIGHTEST / max(strongest(old) * became, 1e-4), 1.0);
        float off = abs(became - 1.0) / max(became, 1.0);
        old *= out.changed;
        age = lerp(age, QUICK, saturate(off * 2.0));
    }
    age = min(age + 1.0, most);
    float share = 1.0 / age;
    out.light = lerp(old, fresh, share);
    out.age = age;
    out.quick = lerp(quick, bright, max(share, 1.0 / QUICK));
    raw = min(raw, SQUARED);
    out.moments = lerp(moments, float2(raw, raw * raw), max(share, 0.04));
    return out;
}

// What the light around a place became, over what the long memory says it was: for matte and for mirrored light. One pixel tells next
// to nothing, because most answers are dark and a few are very bright. Nor may a pixel be held against the light around it, or a
// shadow in a corner would fill up. So this takes 25 pixels, and holds the last few pictures of each against its own long memory.
float2 became(Own *own, uint2 size, Guide now, int2 middle, float far, float slack)
{
    float2 was = 0, one = 0, two = 0;
    float all = 0;
    for (int y = -2; y <= 2; y++) for (int x = -2; x <= 2; x++)
    {
        int2 pixel = middle + int2(x, y) * 4;
        if (!inside(pixel, size)) continue;
        Guide old = guide_at(own.guide_old, pixel);
        // Around a face the distance changes quickly, and any part of the same thing will do.
        if (!old.belongs(now) || abs(old.far - far) > slack * 6.0) continue;
        float2 known = float2(luminance(textures[own.matte_old][pixel].rgb), luminance(textures[own.shine_old][pixel].rgb));
        float2 off = textures[own.quick_old][pixel].rg - known;
        was += known;
        one += off;
        two += off * off;
        all += 1;
    }
    if (all < 6) return 1;
    was /= all;
    one /= all;
    // How far that mean can be off by chance.
    float2 chance = 2.0 * sqrt(max(two / all - one * one, 0) / (all - 1.0)) + 0.05 * was + 1e-4;
    return max(was + sign(one) * max(abs(one) - chance, 0), 0) / max(was, 1e-4);
}

[shader("compute")]
[numthreads(8, 8, 1)]
void follow(uint3 id : SV_DispatchThreadID)
{
    Frame *frame = push.frame;
    Own *own = push.own;
    int2 pixel = int2(id.xy);
    if (any(id.xy >= frame.size)) return;
    float far = textures[frame.far][pixel].r;
    Surface surface = unpack(numbers[own.surface][pixel]);
    Guide now = { surface.normal, max(far, 0), surface.rough, surface.model, owner_of(frame, numbers[frame.visible][pixel].xy) };
    written_numbers[own.guide_out][pixel] = uint4(now.pack(), 0, 0);
    // A repaint keeps demodulated illumination. A ray that actually picked up different light does not.
    bool fresh = (frame.flags & (FRESH | LEAPS)) != 0 || (frame.changed != nullptr && textures[own.diffuse][pixel].a < 0);
    if (far <= 0)
    {
        images[own.matte_out][pixel] = 0;
        images[own.shine_out][pixel] = 0;
        images[own.way_out][pixel] = 0;
        images[own.gleam_out][pixel] = 0;
        images[own.moments_out][pixel] = 0;
        // The sky has no light to settle, but its haze gets calm in grow.slang. That believes half of how long something was there, so
        // sky that did not just appear counts twice and keeps all of its memory.
        int2 was = int2(floor(float2(pixel) + 0.5 + textures[own.motion][pixel].xy));
        float age = !fresh && inside(was, frame.size) && guide_at(own.guide_old, was).far <= 0 ? textures[own.quick_old][was].b * MOST : 0;
        images[own.quick_out][pixel] = float4(0, 0, min(age + 1.0, 2.0 * MOST + 1.0) / MOST, 0);
        if (frame.haze_count > 0) images[own.air_out][pixel] = float4(0, 0, 0, 1);
        return;
    }
    // As it comes back out of a file, so that the same surface is the same number in the next picture.
    now = Guide.read(now.pack());
    float2 uv = (float2(pixel) + 0.5 + frame.now.jitter * frame.size) / frame.size;
    float3 ray = frame.now.ray(uv);
    float3 there = frame.now.eye + ray * far;
    float old_far = textures[own.specular][pixel].a;
    float2 at = float2(pixel) + 0.5 + textures[own.motion][pixel].xy;
    float pixel_wide = 2.0 * length(frame.now.right) / frame.size.x * far;
    float slant = max(abs(dot(surface.normal, normalize(ray))), 0.1);
    // Somebody who walks towards the lens moves a few centimetres in a picture at most.
    float slack = surface.model == STRAND ? 0.03 : 0.006 * far + 2.0 * pixel_wide / slant;

    Known matte = (Known)0, shine = (Known)0;
    bool curved = false;
    if (!fresh)
    {
        matte = look_back(own, frame.size, now, at, old_far, slack);
        shine = matte;
        // A picture in a real mirror moves with what it shows, not with the mirror. On anything rougher most of the shine is lamps
        // and their shadows, which stay where they are.
        // One ray says little about how far behind the mirror that is, and pixels that disagree tear the picture into patches.
        float seen = 0, rays = 0;
        if (surface.model != STRAND && surface.model != EYE && surface.rough < 0.16)
        {
            for (int y = -2; y <= 2; y++) for (int x = -2; x <= 2; x++)
            {
                float ray = textures[own.shine][clamp(pixel + int2(x, y), 0, int2(frame.size) - 1)].a;
                if (ray <= 0 || ray > 6e4) continue;
                seen += 1.0 / (ray + 0.05);
                rays += 1;
            }
            seen = rays > 0 ? rays / seen : 0;
            if (matte.weight > 0 && matte.shine.a > 0) seen = rays > 0 ? lerp(matte.shine.a / matte.weight, seen, 0.2) : matte.shine.a / matte.weight;
        }
        // The picture in something small and round, such as an eyeball or a silver ball, hardly lies behind its surface.
        float round = 0;
        for (int i = 0; i < 4 && surface.rough < 0.16 && surface.model != STRAND; i++)
        {
            int2 other = clamp(pixel + int2(i == 0 ? 1 : i == 1 ? -1 : 0, i == 2 ? 1 : i == 3 ? -1 : 0), 0, int2(frame.size) - 1);
            round = max(round, 1.0 - dot(surface.normal, unpack(numbers[own.surface][other]).normal));
        }
        curved = round >= 0.004;
        if (seen > 0 && !curved)
        {
            float3 behind = frame.before.see(there + normalize(ray) * seen);
            Known other = look_back(own, frame.size, now, behind.xy * frame.size - frame.now.jitter * frame.size, old_far, slack);
            // Where a round thing bends the mirror picture, this place lies elsewhere and the surface itself is the better guess.
            if (other.weight > 0.3) shine = other;
        }
    }
    // Something that is no number would stay one for ever.
    if (!matte.sound()) matte = (Known)0;
    if (!shine.sound()) shine = (Known)0;
    float3 matte_now = textures[own.matte][pixel].rgb;
    float4 shine_now = textures[own.shine][pixel];
    if (!all(isfinite(matte_now))) matte_now = 0;
    if (!all(isfinite(shine_now))) shine_now = 0;
    float over = matte.weight > 0 ? 1.0 / matte.weight : 0, over_shine = shine.weight > 0 ? 1.0 / shine.weight : 0;
    float2 ages = float2(matte.quick.b * over, shine.quick.a * over_shine) * MOST;
    float2 turned = matte.weight > 0 ? became(own, frame.size, now, int2(floor(at)), old_far, slack) : 1;

    float4 usual = matte.moments * over;
    // Whoever has no memory gets his light from his neighbours too, and they cannot spread what was cut away.
    float2 most_now = lerp(20.0, 5.0, saturate(ages / YOUNG));
    float cut = without_sparks(own.matte, pixel, frame.size, matte_now, most_now.x, usual.x + 6.0 * sqrt(max(usual.y - usual.x * usual.x, 0)));
    float2 raw = float2(luminance(matte_now), luminance(shine_now.rgb));
    matte_now *= cut;
    float cut_shine = without_sparks(own.shine, pixel, frame.size, shine_now.rgb, most_now.y, usual.z + 6.0 * sqrt(max(usual.w - usual.z * usual.z, 0)));
    // A wet eye mirrors a lamp in one or two pixels, every picture again. That is what makes it look alive, and no spark.
    if (surface.model == EYE) cut_shine = 1;
    shine_now.rgb *= cut_shine;

    // Somebody who gets up walks from the dark into the light. The memory of his face came along, but the light stayed where it was.
    float gone = length(there - frame.before.eye - frame.before.ray((at + frame.now.jitter * frame.size) / frame.size) * old_far);
    // A mirror shows few lamps well, so its light needs a longer memory or it sparkles.
    float2 known = max(float2(1, 5) * PATH / max(gone, 1e-4), float2(2, 4));
    Step a = learn(matte_now, min(raw.x, luminance(matte_now) * 8.0), matte.matte.rgb * over, ages.x, usual.xy, matte.quick.r * over, turned.x, min(MOST, known.x));
    // A narrow mirror shows sharp things, and those have to follow at once. So does the shine of hair, or it smears into blobs.
    float most = surface.model == STRAND ? 14.0 : surface.model == EYE || curved ? 6.0 : lerp(20.0, MOST, smoothstep(0.1, 0.5, surface.rough));
    Step b = learn(shine_now.rgb, min(raw.y, luminance(shine_now.rgb) * 8.0), shine.shine.rgb * over_shine, ages.y, shine.moments.zw * over_shine, shine.quick.g * over_shine, turned.y, min(most, known.y));
    float seen_old = shine.shine.a * over_shine;
    float seen = shine_now.a < 6e4 ? (seen_old > 0 ? lerp(seen_old, shine_now.a, 0.1) : shine_now.a) : seen_old;

    float4 way = float4(lerp(clamp(matte.way.xyz * over * a.changed, -2e4, 2e4), textures[own.way][pixel].xyz * cut, 1.0 / a.age), 0);
    way.w = lerp(matte.way.w * over, catches(surface.normal, way, luminance(a.light), surface.model), 1.0 / a.age);
    images[own.way_out][pixel] = way;
    float4 gleam = float4(lerp(clamp(shine.gleam.xyz * over_shine * b.changed, -2e4, 2e4), textures[own.gleam][pixel].xyz * cut_shine, 1.0 / b.age), 0);
    gleam.w = lerp(shine.gleam.w * over_shine, mirrors(surface.normal, -normalize(ray), gleam, luminance(b.light), surface.rough, surface.model), 1.0 / b.age);
    images[own.gleam_out][pixel] = gleam;
    images[own.matte_out][pixel] = float4(a.light, 0);
    images[own.shine_out][pixel] = float4(b.light, seen);
    images[own.moments_out][pixel] = float4(a.moments, b.moments);
    if (frame.haze_count > 0)
    {
        // Mist has no edges of its own, so it only has to know whether the picture was here before.
        float4 air = textures[own.air][pixel];
        float2 there_before = at / frame.size;
        float4 air_before = textures[own.air_old].SampleLevel(samplers[CLAMP], there_before, 0);
        if (!fresh && all(there_before > 0) && all(there_before < 1) && all(isfinite(air_before))) air = lerp(air_before, air, 1.0 / 20.0);
        images[own.air_out][pixel] = air;
    }
    images[own.quick_out][pixel] = float4(a.quick, b.quick, a.age / MOST, b.age / MOST);
}

// The first step of `calm` finds out how sure each pixel is and hands that on beside the light.
float doubt(float2 moments, float age)
{
    float spread = max(moments.y - moments.x * moments.x, 0);
    // Too few answers do not know their own spread, so then the brightness itself stands for it.
    if (age < 5.0) spread = max(spread, square(moments.x) * 1.5);
    return spread / max(age, 1.0);
}

[shader("compute")]
[numthreads(8, 8, 1)]
void calm(uint3 id : SV_DispatchThreadID)
{
    Frame *frame = push.frame;
    Own *own = push.own;
    int2 pixel = int2(id.xy);
    if (any(id.xy >= frame.size)) return;
    Guide here = guide_at(own.guide, pixel);
    if (here.far <= 0)
    {
        images[push.matte_out][pixel] = textures[push.matte_in][pixel];
        images[push.shine_out][pixel] = textures[push.shine_in][pixel];
        images[push.way_out][pixel] = textures[push.way_in][pixel];
        images[push.gleam_out][pixel] = textures[push.gleam_in][pixel];
        return;
    }
    bool first = push.step == 1;
    // One over the distance runs in a straight line over a flat surface, whichever way it is turned.
    float flat = 1.0 / here.far;
    float2 slope = 0;
    {
        int2 most = int2(frame.size) - 1;
        float l = guide_at(own.guide, max(pixel - int2(1, 0), 0)).far, r = guide_at(own.guide, min(pixel + int2(1, 0), most)).far;
        float u = guide_at(own.guide, max(pixel - int2(0, 1), 0)).far, d = guide_at(own.guide, min(pixel + int2(0, 1), most)).far;
        float a = l > 0 ? flat - 1.0 / l : 1e9, b = r > 0 ? 1.0 / r - flat : 1e9;
        slope.x = abs(a) < abs(b) ? a : b;
        a = u > 0 ? flat - 1.0 / u : 1e9;
        b = d > 0 ? 1.0 / d - flat : 1e9;
        slope.y = abs(a) < abs(b) ? a : b;
        slope = select(abs(slope) > flat * 0.1, 0.0, slope);
    }
    float pixel_wide = 2.0 * length(frame.now.right) / frame.size.x * here.far;
    bool hair = here.model == STRAND;
    float slack = hair ? 0.012 : 2.5 * pixel_wide + 0.0015 * here.far;

    // How unsure this pixel is, smoothed over its neighbours, because one alone does not know that well.
    float2 unsure = 0;
    float all = 0;
    float2 ages = textures[own.quick][pixel].ba * MOST;
    for (int y = -1; y <= 1; y++) for (int x = -1; x <= 1; x++)
    {
        int2 other = clamp(pixel + int2(x, y), 0, int2(frame.size) - 1);
        float share = (x == 0 ? 2.0 : 1.0) * (y == 0 ? 2.0 : 1.0);
        if (first)
        {
            float4 moments = textures[own.moments][other];
            float2 age = textures[own.quick][other].ba * MOST;
            unsure += share * float2(doubt(moments.xy, age.x), doubt(moments.zw, age.y));
        }
        else unsure += share * float2(textures[push.matte_in][other].a, textures[push.shine_in][other].a);
        all += share;
    }
    unsure = sqrt(unsure / all);
    float2 bright = float2(luminance(textures[push.matte_in][pixel].rgb), luminance(textures[push.shine_in][pixel].rgb));
    float2 loose = 1.0 / (float2(3.0, 2.0) * unsure + 0.01 * bright + 1e-4);
    // Whoever knows only a few answers cannot judge by brightness. One that got a dark answer would refuse its bright neighbours,
    // while those take it in, and everything would stay too dark for half a second after a cut.
    loose *= saturate((ages - 1.0) / YOUNG);

    // Hair is one pixel wide, so only the closest neighbours are the same lock. A narrow mirror shows an edge as sharp as it is.
    float matte_turn = here.model == SKIN ? 24.0 : 48.0, shine_turn = lerp(600.0, 40.0, sqrt(here.rough));
    bool soft_shine = hair ? push.step <= 1 : here.model != EYE && float(push.step) <= (ages.y < YOUNG ? 8.0 : 2.0) + here.rough * 30.0;
    bool soft_matte = !hair || push.step <= 2;
    static const float KERNEL[3] = { 0.375, 0.25, 0.0625 };
    float4 matte_sum = 0, shine_sum = 0, way_sum = 0, gleam_sum = 0;
    float matte_all = 0, shine_all = 0;
    // Keep only the centre's variance across the loop. Read unfiltered colours and directions again
    // where needed so four extra float4s do not spill on drivers that limit registers.
    float matte_variance = 0, shine_variance = 0;
    for (int y = -2; y <= 2; y++) for (int x = -2; x <= 2; x++)
    {
        // The corners hardly weigh in, and without them it takes half the time.
        if (abs(x) + abs(y) > 2) continue;
        int2 side = int2(x, y) * push.step, other = pixel + side;
        if (!inside(other, frame.size)) continue;
        float share = KERNEL[abs(x)] * KERNEL[abs(y)];
        float4 m = textures[push.matte_in][other], s = textures[push.shine_in][other];
        if (first)
        {
            float4 moments = textures[own.moments][other];
            float2 age = textures[own.quick][other].ba * MOST;
            m.a = doubt(moments.xy, age.x);
            s.a = doubt(moments.zw, age.y);
        }
        float2 weight = share;
        if (x != 0 || y != 0)
        {
            Guide it = guide_at(own.guide, other);
            if (it.far <= 0 || !it.belongs(here)) continue;
            float wanted = 1.0 / max(flat + dot(slope, float2(side)), 1e-5);
            weight *= exp(-abs(it.far - (hair ? here.far : wanted)) / slack);
            float turn = saturate(dot(it.normal, here.normal));
            if (hair) turn = 1;
            weight *= pow(turn, float2(matte_turn, shine_turn));
            weight.y *= exp(-abs(it.rough - here.rough) * 12.0);
            weight *= exp(-abs(float2(luminance(m.rgb), luminance(s.rgb)) - bright) * loose);
        }
        matte_sum += float4(m.rgb * weight.x, m.a * weight.x * weight.x);
        way_sum += textures[push.way_in][other] * weight.x;
        matte_all += weight.x;
        shine_sum += float4(s.rgb * weight.y, s.a * weight.y * weight.y);
        gleam_sum += textures[push.gleam_in][other] * weight.y;
        shine_all += weight.y;
        if (x == 0 && y == 0)
        {
            matte_variance = m.a;
            shine_variance = s.a;
        }
    }
    if (soft_matte)
    {
        images[push.matte_out][pixel] = float4(matte_sum.rgb / matte_all, matte_sum.a / (matte_all * matte_all));
        images[push.way_out][pixel] = way_sum / matte_all;
    }
    else
    {
        images[push.matte_out][pixel] = float4(textures[push.matte_in][pixel].rgb, matte_variance);
        images[push.way_out][pixel] = textures[push.way_in][pixel];
    }
    if (soft_shine)
    {
        images[push.gleam_out][pixel] = gleam_sum / shine_all;
        images[push.shine_out][pixel] = float4(shine_sum.rgb / shine_all, shine_sum.a / (shine_all * shine_all));
    }
    else
    {
        images[push.gleam_out][pixel] = textures[push.gleam_in][pixel];
        images[push.shine_out][pixel] = float4(textures[push.shine_in][pixel].rgb, shine_variance);
    }
}

[shader("compute")]
[numthreads(8, 8, 1)]
void join(uint3 id : SV_DispatchThreadID)
{
    Frame *frame = push.frame;
    Own *own = push.own;
    uint2 pixel = id.xy;
    if (any(pixel >= frame.size)) return;
    float3 light = textures[own.color][pixel].rgb;
    if (textures[frame.far][pixel].r > 0)
    {
        float3 matte = textures[push.matte_in][pixel].rgb;
        float4 way = textures[push.way_in][pixel];
        Surface surface = unpack(numbers[own.surface][pixel]);
        matte *= clamp(catches(surface.normal, way, luminance(matte), surface.model) / max(way.w, 1e-3), 0.25, 4.0);
        light += matte * max(textures[own.diffuse][pixel].rgb, LEAST_COLOR);
        float3 shine = textures[push.shine_in][pixel].rgb;
        float4 gleam = textures[push.gleam_in][pixel];
        float3 view = -normalize(frame.now.ray((float2(pixel) + 0.5 + frame.now.jitter * frame.size) / frame.size));
        shine *= clamp(mirrors(surface.normal, view, gleam, luminance(shine), surface.rough, surface.model) / max(gleam.w, 1e-3), 0.25, 4.0);
        light += shine * max(textures[own.specular][pixel].rgb, LEAST_COLOR);
        // The haze over far things, as shade.slang does it.
        float3 along = frame.now.ray((float2(pixel) + 0.5 + frame.now.jitter * frame.size) / frame.size);
        light = through_air(frame, light / frame.exposure, frame.now.eye, normalize(along), length(along) * textures[frame.far][pixel].r) * frame.exposure;
        if (frame.haze_count > 0)
        {
            // How much is lost on the way is known exactly. What is added gets a wide and soft filter.
            float far = textures[frame.far][pixel].r, sum = 0;
            float3 air = 0;
            for (int y = -3; y <= 3; y++) for (int x = -3; x <= 3; x++)
            {
                int2 other = clamp(int2(pixel) + int2(x, y) * 3, 0, int2(frame.size) - 1);
                float weight = exp(-(x * x + y * y) * 0.2) * exp(-abs(textures[frame.far][other].r - far) / (0.1 * far));
                air += textures[own.air_new][other].rgb * weight;
                sum += weight;
            }
            light = light * textures[own.air][pixel].a + air / sum;
        }
    }
    images[own.lit_out][pixel] = float4(min(light, 6e4), 1);
}
