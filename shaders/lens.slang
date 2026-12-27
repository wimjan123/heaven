// What a real lens does to things that are not in focus. It works on the clean picture, as light, so that a bright lantern
// in the back turns into a bright disc and not into a grey smear.
import table;

struct Push
{
    uint from, far, half_in, half_out, tiles_in, tiles_out, blur, out;
    // Where hair was seen lately: how often, and how far away.
    uint motion, hair_in, hair_out, fresh;
    float2 size;
    float2 small;
    // Metres in focus, and how many half size pixels wide the disc of something infinitely far is.
    float focus, strength;
    float most;
}
[[vk::push_constant]] Push push;

// Half the width of the disc in half size pixels. Below zero for what is closer than the focus.
float disc(float far)
{
    if (far <= 0) far = 1e4;
    return clamp((1 - push.focus / far) * push.strength, -push.most, push.most);
}

// The closest of sixteen places. A thin strand only fills every second or third pixel of a picture, and between those the lens
// would take it for the wall behind it.
float closest_around(float2 uv)
{
    uint2 pixels;
    textures[push.far].GetDimensions(pixels.x, pixels.y);
    float closest = 1e4;
    for (int corner = 0; corner < 4; corner++)
    {
        float2 side = float2(corner & 1, corner >> 1) * 2.0 - 1.0;
        float4 far = textures[push.far].GatherRed(samplers[NEAREST], uv + side / float2(pixels));
        for (int i = 0; i < 4; i++) if (far[i] > 0) closest = min(closest, far[i]);
    }
    return closest;
}

// How much of what stands here is out of focus, from 0 to 1. The distances shift a little every picture while the picture itself
// stands still, so an edge fades over a pixel or two. One hard answer would leave a row of dots along it.
float out_of_focus(float2 uv)
{
    uint2 pixels;
    textures[push.far].GetDimensions(pixels.x, pixels.y);
    float2 at = uv * float2(pixels) - 0.5, part = frac(at);
    int2 first = int2(floor(at));
    float sum = 0, all = 0, strands = 0, soft = 0;
    for (int y = -1; y <= 2; y++) for (int x = -1; x <= 2; x++)
    {
        int2 there = clamp(first + int2(x, y), 0, int2(pixels) - 1);
        float2 now = textures[push.far][there].rg;
        float far = now.r;
        float2 gap = max(1.0 - abs(float2(x, y) - part) / 1.5, 0.0);
        float weight = gap.x * gap.y;
        sum += weight * smoothstep(0.6, 2.2, abs(disc(far)) * 2.0);
        all += weight;
        // A strand fills a pixel only in some pictures. Where one was seen in a sixth of them, all of it is hair. Each of these
        // counts by how near it is, because one answer for a whole pixel of a smaller picture makes stairs along a braid.
        float2 hair = textures[push.hair_in][min(int2((float2(there) + 0.5) / float2(pixels) * push.size), int2(push.size) - 1)].rg;
        // A cheek in front of the hair is no gap between strands. Its edge would be eaten away in steps.
        bool before = now.g == 0 && far > 0 && far < hair.g;
        float often = hair.g > 0 ? weight * saturate(hair.r * (before ? 1.0 : 6.0)) : 0;
        strands += often;
        soft += often * smoothstep(0.6, 2.2, abs(disc(hair.g)) * 2.0);
    }
    return strands > 0 ? lerp(sum / all, soft / strands, strands / all) : sum / all;
}

// Keep how often hair was in each spot during the last ten pictures or so. It goes along with what moves.
[shader("compute")]
[numthreads(8, 8, 1)]
void remember(uint3 id : SV_DispatchThreadID)
{
    if (any(float2(id.xy) >= push.size)) return;
    float2 uv = (float2(id.xy) + 0.5) / push.size;
    uint2 pixels;
    textures[push.far].GetDimensions(pixels.x, pixels.y);
    int2 here = int2(uv * float2(pixels)), last = int2(pixels) - 1, from = here;
    float2 now = textures[push.far][here].rg;
    // A gap between strands goes along with the strands, and not with the wall you see through it.
    float close = now.g > 0 ? 0 : 1e4;
    for (int y = -2; y <= 2; y++) for (int x = -2; x <= 2; x++)
    {
        int2 at = clamp(here + int2(x, y), 0, last);
        float gap = float(x * x + y * y);
        if (gap < close && textures[push.far][at].g > 0) { close = gap; from = at; }
    }
    float2 was = uv + textures[push.motion][from].rg / float2(pixels);
    float2 old = float2(now.g, now.g > 0 ? now.r : 0);
    if (push.fresh == 0 && all(was > 0) && all(was < 1)) old = float2(textures[push.hair_in].SampleLevel(samplers[CLAMP], was, 0).r, textures[push.hair_in].SampleLevel(samplers[NEAREST], was, 0).g);
    // Where no hair is left around, it has moved on.
    float share = close > 100 ? old.x * 0.6 : lerp(old.x, now.g, 0.1);
    images[push.hair_out][id.xy] = float4(share, now.g > 0 ? now.r : share > 0.01 ? old.y : 0, 0, 0);
}

[shader("compute")]
[numthreads(8, 8, 1)]
void prepare(uint3 id : SV_DispatchThreadID)
{
    if (any(float2(id.xy) >= push.small)) return;
    float2 uv = (float2(id.xy) + 0.5) / push.small;
    float closest = closest_around(uv);
    images[push.half_out][id.xy] = float4(textures[push.from].SampleLevel(samplers[CLAMP], uv, 0).rgb, disc(closest));
}

// The widest disc in each square of 16 pixels, so that most of the picture has nothing to do.
[shader("compute")]
[numthreads(8, 8, 1)]
void tiles(uint3 id : SV_DispatchThreadID)
{
    if (any(float2(id.xy) * 16 >= push.small)) return;
    float near = 0, far = 0;
    for (uint y = 0; y < 16; y += 2) for (uint x = 0; x < 16; x += 2)
    {
        float size = textures[push.half_in][min(id.xy * 16 + uint2(x, y), uint2(push.small) - 1)].a;
        near = max(near, -size);
        far = max(far, size);
    }
    images[push.tiles_out][id.xy] = float4(near, far, 0, 0);
}

static const int COUNT = 72;

[shader("compute")]
[numthreads(8, 8, 1)]
void gather(uint3 id : SV_DispatchThreadID)
{
    if (any(float2(id.xy) >= push.small)) return;
    float4 own = textures[push.half_in][id.xy];
    float near_reach = 0, far_reach = 0;
    int2 tile = int2(id.xy) / 16, last = int2((push.small - 1) / 16);
    // As many squares away as the widest disc can reach, which is two up to a height of 1400 pixels.
    int around = int(ceil(push.most / 16.0));
    for (int y = -around; y <= around; y++) for (int x = -around; x <= around; x++)
    {
        float2 size = textures[push.tiles_in][clamp(tile + int2(x, y), 0, last)].xy;
        // A disc only counts when it can come this far.
        float gap = max(max(abs(x), abs(y)) - 1, 0) * 16.0;
        if (size.x > gap) near_reach = max(near_reach, size.x);
        if (size.y > gap) far_reach = max(far_reach, size.y);
    }
    float reach = max(near_reach, max(own.a, 0.0));
    // Below zero says that this is sharp and no part of what is soft.
    if (reach < 0.5) { images[push.blur][id.xy] = float4(own.rgb, -1); return; }

    float3 back = own.rgb * 1e-3, front = 0;
    float back_sum = 1e-3, front_sum = 0;
    // Turned by the pixel, and the soft filter in `mix` takes the pattern away.
    float turn = frac(52.9829189 * frac(dot(float2(id.xy), float2(0.06711056, 0.00583715)))) * 2.0 * PI;
    for (int i = 0; i < COUNT; i++)
    {
        float r = reach * sqrt((i + 0.5) / COUNT), phi = i * 2.39996323 + turn;
        float2 uv = (float2(id.xy) + 0.5 + r * float2(cos(phi), sin(phi))) / push.small;
        float4 it = textures[push.half_in].SampleLevel(samplers[NEAREST], uv, 0);
        // Light of a wide disc is spread thin.
        float behind = min(max(it.a, 0.0), max(own.a, 0.0));
        float weight = saturate(behind - r + 1.0) / max(square(behind), 1.0) * (it.a > -0.5 ? 1.0 : 0.0);
        back += it.rgb * weight;
        back_sum += weight;
        float before = -it.a;
        weight = saturate(before - r + 1.0) * (before > 0.5 ? 1.0 : 0.0) / max(square(before), 1.0);
        front += it.rgb * weight;
        front_sum += weight;
    }
    float cover = saturate(front_sum * square(reach) / COUNT * 1.15);
    float3 color = lerp(back / back_sum, front_sum > 0 ? front / front_sum : 0, cover);
    images[push.blur][id.xy] = float4(color, cover);
}

[shader("compute")]
[numthreads(8, 8, 1)]
void mix(uint3 id : SV_DispatchThreadID)
{
    if (any(float2(id.xy) >= push.size)) return;
    float2 uv = (float2(id.xy) + 0.5) / push.size;
    float2 at = uv * push.small - 0.5, part = frac(at);
    int2 first = int2(floor(at));
    float3 soft = 0;
    float all = 0, cover = 0, everything = 0;
    for (int y = -1; y <= 2; y++) for (int x = -1; x <= 2; x++)
    {
        float4 it = textures[push.half_in][clamp(first + int2(x, y), 0, int2(push.small) - 1)];
        float2 gap = max(1.0 - abs(float2(x, y) - part) / 1.75, 0.0);
        float weight = gap.x * gap.y;
        everything += weight;
        cover += weight * max(it.a, 0.0);
        // The wall next to a sharp sleeve takes nothing of the sleeve.
        if (it.a < 0) continue;
        soft += it.rgb * weight;
        all += weight;
    }
    // Right beside the sleeve hardly any of it is left, and then the sharp picture knows better. A switch from one to the other
    // would draw the pixels of the half picture along the edge.
    float share = max(out_of_focus(uv), cover / everything) * saturate(all / everything * 2.0);
    soft = all > 0 ? soft / all : 0;
    images[push.out][id.xy] = float4(lerp(textures[push.from][id.xy].rgb, soft, share), 1);
}
