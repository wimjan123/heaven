// Cloth of the wardrobe library stays outside the skin that it lies on, however she moves. Each point knows eight points of that
// skin, which came along in its own shape and followed the bones with it (deform.slang), and how far in front of them it has to be.
// heaven-bake/src/wear/write.rs works both out, and heaven-anim/src/keep.rs does the same as this one for whoever measures clothes.
import table;
import flesh;

struct Keep
{
    // The point that decides for this one. A button goes along as a whole with the cloth under its middle.
    uint anchor;
    uint16_t skin[8];
    uint16_t least;
    uint16_t limit; // Maximum correction in hundredths of a millimetre. Zero is unlimited.
}

struct Push
{
    float3 *loose;
    uint2 *frames;
    Keep *keeps;
    float3 *points;
    // How many points are cloth. The skin comes behind them.
    uint count;
    uint spare;
    // What is firm around it, or nothing. It pressed on the loose points already, and has the last word here as well.
    Press *press;
}
[[vk::push_constant]] Push push;

// Metres. How far a point of the skin counts for where its surface is, and between which distances it stops to count at all.
static const float WIDE = 0.022, NEAR = 0.10, FAR = 0.18;
static const float LOWEST = -0.1;

float3 cloth(uint point)
{
    Keep it = push.keeps[point];
    float3 at = push.loose[it.anchor];
    float least = 1e9;
    for (uint i = 0; i < 8; i++)
    {
        float3 d = push.loose[push.count + it.skin[i]] - at;
        least = min(least, dot(d, d));
    }
    float3 middle = 0, way = 0;
    float sum = 0;
    for (uint i = 0; i < 8; i++)
    {
        uint skin = push.count + it.skin[i];
        float3 there = push.loose[skin], d = there - at;
        float weight = exp((least - dot(d, d)) / (2.0 * WIDE * WIDE));
        middle += there * weight;
        way += unfold(push.frames[skin].x) * weight;
        sum += weight;
    }
    float size = length(way);
    way = size > 1e-6 ? way / size : float3(0);
    float front = dot(at - middle / sum, way), more = LOWEST + float(it.least) * 1e-5 - front;
    // Between two legs their skins look at each other, and there is no way out of both.
    float share = smoothstep(FAR, NEAR, sqrt(least)) * smoothstep(0.55, 0.85, size / sum);
    float move = max(more, 0.0) * share;
    if (it.limit != 0) move = min(move, float(it.limit) * 1e-5);
    return push.loose[point] + way * move;
}

// Keeping it off the skin may push it into what presses on both.
float3 held(uint point, float3 at)
{
    if (push.press == nullptr) return at;
    float3 core = push.press.posed[point];
    uint near = near_ones(push.press, core, at);
    return near == 0 ? at : pressed_back(push.press, core, at, unfold(push.frames[point].x), 0, 0, near);
}

[shader("compute")]
[numthreads(64, 1, 1)]
void keep(uint3 id : SV_DispatchThreadID)
{
    uint point = id.x;
    if (point >= push.count) return;
    Keep it = push.keeps[point];
    if ((it.anchor & 0x80000000u) == 0)
    {
        push.points[point] = held(point, cloth(point));
        return;
    }
    // A sewn strip keeps its place on the triangle, even when its three corners
    // move differently. Read the loose points so no thread depends on another.
    uint a = it.anchor & 0x7fffffffu, b = uint(it.skin[0]) | (uint(it.skin[1]) << 16), c = uint(it.skin[2]) | (uint(it.skin[3]) << 16);
    float3 p = held(a, cloth(a));
    float3 x = held(b, cloth(b)) - p;
    float3 y = held(c, cloth(c)) - p;
    float u = asfloat(uint(it.skin[4]) | (uint(it.skin[5]) << 16));
    float v = asfloat(uint(it.skin[6]) | (uint(it.skin[7]) << 16));
    float h = asfloat(uint(it.least) | (uint(it.limit) << 16));
    float3 outwards = cross(x, y);
    push.points[point] = held(point, p + x * u + y * v + outwards * (h / max(length(outwards), 1e-12)));
}
