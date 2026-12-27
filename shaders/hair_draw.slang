// Draws strands into a buffer with the nearest one for every pixel. A strand is mostly thinner than a pixel, and then it is
// drawn with that much less chance. The resolve turns the chances back into thin lines.
import table;
import frame;
import hair;

struct Push
{
    Frame *frame;
    uint64_t *pixels;
    uint thing;
}
[[vk::push_constant]] Push push;

// Depth first, so that the highest number is the nearest: 26 bits of near / distance, 10 of the thing, 20 of the strand and 8 of
// the point.
static const uint WHAT_BITS = 28;

void dot_at(int2 pixel, float depth, uint what)
{
    if (any(pixel < 0) || any(pixel >= int2(push.frame.size))) return;
    if (textures[push.frame.depth][pixel].r >= depth) return;
    uint64_t value = uint64_t(asuint(depth) >> 4) << 38 | uint64_t(push.thing) << WHAT_BITS | uint64_t(what);
    uint64_t *here = &push.pixels[pixel.y * push.frame.size.x + pixel.x];
    // Looking first is much cheaper than writing.
    if (*here < value) InterlockedMax(*here, value);
}

// A strand covers more pixels than it is wide, because the network loses single ones. The reviewers judged the hair like this,
// and it is the same however many pixels are drawn.
static const float THICK = 2.5;

[shader("compute")]
[numthreads(64, 1, 1)]
void draw(uint3 id : SV_DispatchThreadID)
{
    Frame *frame = push.frame;
    Thing *thing = &frame.things[push.thing];
    Hairdo *hair = thing.hair;
    if (id.x >= hair.count) return;
    Strand strand = hair.strands[hair.first + id.x];
    StrandPoint *points = &hair.points[strand.first];
    Hang hang = Hang::of(frame, thing, strand, false);
    Dice dice = Dice::roll(uint2(id.x, push.thing), 0, 5);
    float chance = dice.next() + float(frame.number & 1023) * 0.75487767;

    float2 size = float2(frame.size);
    // How wide a pixel of this picture is, one metre away.
    float pixel = 2.0 * length(frame.now.right) / size.x;
    float3 last = 0;
    float last_width = 0;
    Head head = {};
    if (hair.head != NONE) head = frame.heads[hair.head];
    for (uint i = 0; i < strand.count; i++)
    {
        StrandPoint point = points[i];
        float3 there = place_point(hair, strand, point, hang, false);
        float3 seen = frame.now.see(there);
        float alone = 1;
        if (hair.head != NONE && strand.triangle == NONE)
        {
            float3 uv = (there - head.low) / (float3(head.cells) * head.cell);
            alone = lerp(hair.alone, 1.0, smoothstep(0.01, 0.1, volumes[head.volume].SampleLevel(samplers[CLAMP], uv, 0).r));
        }
        // Pixels, as they lie after this picture's shake.
        float3 at = float3((seen.xy - frame.now.jitter) * size, 1.0 / seen.z);
        float width = width_at(hair, strand, point) * alone * THICK / pixel;
        float3 a = last, b = at;
        float wide_a = last_width, wide_b = width;
        last = seen.z > frame.now.near ? at : 0;
        last_width = width;
        if (i == 0 || a.z <= 0 || seen.z <= frame.now.near) continue;
        if (max(a.x, b.x) < -4 || max(a.y, b.y) < -4 || min(a.x, b.x) > size.x + 4 || min(a.y, b.y) > size.y + 4) continue;

        // Written so that something that is no number is left out as well, because a walk along that would never end.
        if (!(abs(a.x) + abs(a.y) + abs(b.x) + abs(b.y) < 1e6)) continue;

        // Walk along the longer side, one pixel at a time.
        bool steep = abs(b.y - a.y) > abs(b.x - a.x);
        if (steep) { a.xy = a.yx; b.xy = b.yx; }
        if (a.x > b.x) { float3 c = a; a = b; b = c; float w = wide_a; wide_a = wide_b; wide_b = w; }
        float edge = steep ? size.y : size.x;
        int from = int(ceil(max(a.x, 0.0) - 0.5)), to = int(ceil(min(b.x, edge) - 0.5));
        if (from >= to) continue;
        float over = 1.0 / (b.x - a.x);
        float lean = sqrt(1.0 + square((b.y - a.y) * over));
        for (int x = from; x < to; x++)
        {
            float share = (float(x) + 0.5 - a.x) * over;
            float3 here = lerp(a, b, share);
            float wide = lerp(wide_a, wide_b, share) * here.z * lean;
            // Steps of the golden ratio along the strand and of its next relative from picture to picture. Chance would leave
            // gaps, and this fills a thin line as evenly as anything can.
            float start = frac(chance + float(x & 1023) * 0.61803399);
            if (!(start < wide)) continue;
            uint what = id.x << POINT_BITS | i - 1;
            // Far beside the picture a number is so large that one more changes nothing, so those never get in here.
            float low = here.y - wide * 0.5 + start, high = here.y + wide * 0.5, side = steep ? size.x : size.y;
            if (high < 0 || low > side) continue;
            int rows = int(ceil(min(high - low, 64.0)));
            for (int row = 0; row < rows; row++)
            {
                int2 pixel = int2(x, int(floor(low)) + row);
                dot_at(steep ? pixel.yx : pixel, frame.now.near * here.z, what);
            }
        }
    }
}
