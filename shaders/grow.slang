// Smooths edges and makes the picture larger, on any card. Every picture looks a little beside the last one, so a few of them
// together know more than there are pixels in one. `grow` adds a small picture to the large one that is kept, and `sharpen`
// gives back the crispness that averaging takes away.
import table;
import frame;

struct Push
{
    Frame *frame;
    uint lit, old, out;
    // For `sharpen`: what goes in and how strong.
    uint from;
    float strength;
    uint motion;
    float2 size;
    // How many pictures long each small pixel was there: the last two numbers, as a share of `LONGEST`.
    uint quick;
    // Its alpha says where a material changed, see repaint.slang.
    uint diffuse;
}
[[vk::push_constant]] Push push;

// How many answers a pixel keeps.
static const float MOST = 24.0;
// MOST in own.slang.
static const float LONGEST = 24.0;
static const float PAST = 0.1;
static const float HAIR_NARROW = 1.0;

// Between 0 and 1, so that one bright dot does not outweigh all others.
static const float SOFT = 4.0;
float3 press(float3 color) { return color / (SOFT + max(color.r, max(color.g, color.b))); }
float3 lift_out(float3 color) { return color * SOFT / max(1.0 - max(color.r, max(color.g, color.b)), 1e-3); }

float3 to_sides(float3 c) { return float3(dot(c, float3(0.25, 0.5, 0.25)), dot(c, float3(0.5, 0, -0.5)), dot(c, float3(-0.25, 0.5, -0.25))); }
float3 from_sides(float3 c) { return float3(c.x + c.y - c.z, c.x + c.z, c.x - c.y - c.z); }

// The kept picture between its pixels, sharper than a straight line would make it (Catmull and Rom, 1974, in five reads).
float4 between(uint picture, float2 at, float2 size)
{
    float2 middle = floor(at - 0.5) + 0.5, f = at - middle;
    float2 w0 = f * (-0.5 + f * (1.0 - 0.5 * f)), w1 = 1.0 + f * f * (-2.5 + 1.5 * f), w2 = f * (0.5 + f * (2.0 - 1.5 * f)), w3 = f * f * (-0.5 + 0.5 * f);
    float2 w12 = w1 + w2, t12 = (middle + w2 / w12) / size, t0 = (middle - 1.0) / size, t3 = (middle + 2.0) / size;
    float4 sum = 0;
    float all = 0;
    float2 places[5] = { float2(t12.x, t0.y), float2(t0.x, t12.y), t12, float2(t3.x, t12.y), float2(t12.x, t3.y) };
    float shares[5] = { w12.x * w0.y, w0.x * w12.y, w12.x * w12.y, w3.x * w12.y, w12.x * w3.y };
    for (int i = 0; i < 5; i++)
    {
        sum += textures[picture].SampleLevel(samplers[CLAMP], places[i], 0) * shares[i];
        all += shares[i];
    }
    return sum / all;
}

// The light of what moves is forgotten sooner than what it looks like, so the longer of its two memories tells how long it was there.
float known_for(int2 pixel) { return max(textures[push.quick][pixel].b, textures[push.quick][pixel].a) * LONGEST; }

[shader("compute")]
[numthreads(8, 8, 1)]
void grow(uint3 id : SV_DispatchThreadID)
{
    Frame *frame = push.frame;
    if (any(float2(id.xy) >= push.size)) return;
    float2 small = float2(frame.size), uv = (float2(id.xy) + 0.5) / push.size;
    // In pixels of the small picture. Its pixel i looked at i + 0.5 + shake.
    float2 at = uv * small, shake = frame.now.jitter * small;
    int2 middle = int2(floor(at - shake));
    float scale = push.size.x / small.x;
    // Hair is dotted: a strand thinner than a pixel is there or not. So more dots count together where there is some.
    float hair = 0;
    for (int i = 0; i < 9; i++) hair = max(hair, textures[frame.far][clamp(middle + int2(i % 3, i / 3) - 1, 0, int2(small) - 1)].g);
    // Something new has no other pictures to smooth it, so its neighbours do.
    float seen = known_for(clamp(middle, 0, int2(small) - 1));
    float change = 0, coverage = 0;
    float narrow = lerp(0.7, lerp(2.6, HAIR_NARROW, hair), saturate((seen - 1.0) / 6.0));
    float3 sum = 0, one = 0, two = 0, low = 1e9, high = -1e9;
    float filled = 0, count = 0, closest = 1e9;
    int2 front = clamp(middle, 0, int2(small) - 1);
    for (int y = -1; y <= 1; y++) for (int x = -1; x <= 1; x++)
    {
        int2 pixel = clamp(middle + int2(x, y), 0, int2(small) - 1);
        float3 color = to_sides(press(max(textures[push.lit][pixel].rgb, 0)));
        float2 gap = (float2(middle + int2(x, y)) + 0.5 + shake - at) * scale;
        float weight = exp(-dot(gap, gap) * narrow);
        if (frame.changed != nullptr)
        {
            float mark = textures[push.diffuse][pixel].a;
            if (mark > 1 || mark < 0)
            {
                change = max(change, mark < 0 ? 1 : mark - 1);
                coverage += weight;
            }
        }
        sum += color * weight;
        filled += weight;
        float shape = (x == 0 ? 1.0 : 0.6) * (y == 0 ? 1.0 : 0.6);
        one += color * shape;
        two += color * color * shape;
        count += shape;
        low = min(low, color);
        high = max(high, color);
        float2 far = textures[frame.far][pixel].rg;
        // What stands in front takes its edge along when it moves.
        if (far.r > 0 && far.r < closest) { closest = far.r; front = pixel; }
    }
    float3 fresh = filled > 1e-4 ? sum / filled : to_sides(press(max(textures[push.lit][clamp(middle, 0, int2(small) - 1)].rgb, 0)));
    float2 motion = textures[push.motion][front].xy / small;
    float2 was = uv + motion;
    float4 kept = 0;
    if ((frame.flags & (FRESH | LEAPS)) == 0 && all(was > 0) && all(was < 1)) kept = between(push.old, was * push.size, push.size);
    float known = max(kept.a, 0) * MOST;

    // With a fixed shot the jitter can hide a thin edge for a picture. Keep those samples.
    bool stationary = (frame.flags & STATIONARY) != 0 && length(motion * push.size) < 0.01;
    float3 old = to_sides(max(kept.rgb, 0));
    if (coverage > 0 && (change >= 0.1 || coverage > 0.5 * filled))
    {
        old = clamp(old, low, high);
        known = min(known, textures[push.diffuse][front].a == 1 && high.x - low.x > 0.04 ? 2.0 : 0.25);
    }
    if (known > 0 && !stationary)
    {
        one /= count;
        two = sqrt(max(two / count - one * one, 0));
        // Thin hair is there in one picture and gone in the next, and only the kept picture knows how much of it there is.
        // But only as long as it stands still: what moves would drag a trail of smoke behind it.
        float still = hair * saturate(1.5 - length(motion * push.size));
        float wide = lerp(1.5, 2.5, still);
        float3 a = max(one - two * wide, low) - 0.002, b = min(one + two * wide, high) + 0.002;
        float3 middle_box = (a + b) * 0.5, half_box = (b - a) * 0.5, off = old - middle_box;
        float3 far = abs(off) / half_box;
        float over = max(far.x, max(far.y, far.z));
        if (over > 1)
        {
            old = middle_box + off / over;
            known *= lerp(1.0, 0.35, saturate(over - 1.0));
        }
        // Every move softens the kept picture a little, so it counts for less then.
        known = min(known, lerp(MOST, lerp(14.0, MOST, still), saturate(length(motion * push.size) * 0.5)));
    }
    // Where something just moved away, the kept picture shows what stood in front. Without this it leaves ripples.
    int2 nearest = clamp(middle, 0, int2(small) - 1);
    if (!stationary && textures[frame.far][nearest].g == 0) known = min(known, max((known_for(nearest) - 1.0) * 0.5, hair * 8.0));
    float weight = saturate(filled);
    float3 color = known > 0 ? lerp(old, fresh, weight / (known + weight)) : fresh;
    images[push.out][id.xy] = float4(max(from_sides(color), 0), min(known + weight, stationary ? 128.0 : MOST) / MOST);
}

[shader("compute")]
[numthreads(8, 8, 1)]
void sharpen(uint3 id : SV_DispatchThreadID)
{
    if (any(float2(id.xy) >= push.size)) return;
    int2 pixel = int2(id.xy), most = int2(push.size) - 1;
    float3 here = textures[push.from][pixel].rgb;
    float3 l = textures[push.from][max(pixel - int2(1, 0), 0)].rgb, r = textures[push.from][min(pixel + int2(1, 0), most)].rgb;
    float3 u = textures[push.from][max(pixel - int2(0, 1), 0)].rgb, d = textures[push.from][min(pixel + int2(0, 1), most)].rgb;
    // As much as there is room for before something gets brighter or darker than everything around it (after AMD's RCAS).
    float3 low = min(here, min(min(l, r), min(u, d))), high = max(here, max(max(l, r), max(u, d)));
    float3 room = min(low / max(4.0 * high, 1e-5), (1.0 - high) / max(4.0 - 4.0 * low, 1e-5));
    float lobe = -min(room.r, min(room.g, room.b)) * push.strength;
    lobe = max(lobe, -0.1875);
    float3 color = (here + lobe * (l + r + u + d)) / (1.0 + 4.0 * lobe);
    // Hardly past its neighbours, or the faint end of a strand becomes a black dot.
    float3 past = (high - low) * PAST;
    images[push.out][pixel] = float4(lift_out(clamp(clamp(color, low - past, high + past), 0, 0.999)), 1);
}
