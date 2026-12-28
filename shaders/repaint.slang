// Lets DLSS drop the old colour of repainted materials while everything else keeps its history. The alpha of the diffuse guide
// says what changed at each input pixel (gather.slang): 1 means nothing, 1 + step a paint changed in this trace, 2 + step a paint
// changed in one of the last few traces, and a negative sign that the light on it changed (shade.slang). A step is at most 1.
import table;
import frame;

struct Push { Frame *frame; uint diffuse, color, out, motion; uint2 size; }
[[vk::push_constant]] Push push;

float3 to_sides(float3 c) { return float3(dot(c, float3(0.25, 0.5, 0.25)), dot(c, float3(0.5, 0, -0.5)), dot(c, float3(-0.25, 0.5, -0.25))); }
float3 from_sides(float3 c) { return float3(c.x + c.y - c.z, c.x + c.z, c.x - c.y - c.z); }

// Before the network, with `out` unset, per input pixel. After it, per output pixel.
[shader("compute")]
[numthreads(8, 8, 1)]
void correct(uint3 id : SV_DispatchThreadID)
{
    Frame *frame = push.frame;
    if (push.out == NONE)
    {
        if (any(id.xy >= frame.size)) return;
        float mark = textures[push.diffuse][id.xy].a;
        if (mark > 2 || (mark >= 0 && mark <= 1.001)) return;
        // Keep real motion beside an untouched foreground object (closer depth) so the network does not scratch or step
        // foreground silhouettes, while still resetting repainted surfaces that sit in front of an untouched background.
        float my_far = textures[frame.far][id.xy].x;
        bool behind_untouched = false;
        for (int y = -1; y <= 1; y++) for (int x = -1; x <= 1; x++)
        {
            int2 near = clamp(int2(id.xy) + int2(x, y), 0, int2(frame.size) - 1);
            if (textures[push.diffuse][near].a <= 1)
            {
                float near_far = textures[frame.far][near].x;
                if (near_far > 0 && (my_far == 0 || near_far < my_far * 0.995)) behind_untouched = true;
            }
        }
        // As in gather.moved, an off-screen previous position means there is no history here. A small step of a fade resets on
        // alternating halves, so the colour follows without a full reset every picture.
        if (mark < 0 || (!behind_untouched && (mark > 1.1 || ((id.x + id.y + frame.number) & 1) == 0)))
            images[frame.motion_out][id.xy] = float4(2.0 * float2(frame.size), 0, 0);
        return;
    }
    if (any(id.xy >= push.size)) return;
    float2 at = ((float2(id.xy) + 0.5) / float2(push.size) - frame.now.jitter) * frame.size;
    int2 middle = int2(floor(at)), last = int2(frame.size) - 1;
    float3 low = 1e9, high = -1e9;
    float peak = 0;
    float center = textures[push.diffuse][clamp(middle, 0, last)].a;
    float3 matte = textures[push.diffuse][clamp(middle, 0, last)].rgb, mean = 0;
    float count = 0;
    for (int y = -2; y <= 2; y++) for (int x = -2; x <= 2; x++)
    {
        int2 pixel = clamp(middle + int2(x, y), 0, last);
        float mark = textures[push.diffuse][pixel].a;
        float3 rgb = textures[push.color][pixel].rgb;
        // The noisy samples of the same changed paint around this pixel.
        if (mark > 1 && all(abs(matte - textures[push.diffuse][pixel].rgb) <= 0.04))
        {
            mean += rgb;
            count++;
        }
        if (abs(x) > 1 || abs(y) > 1) continue;
        peak = max(peak, mark < 0 ? 1 : mark > 2 ? mark - 2 : mark - 1);
        float3 c = to_sides(textures[push.color][pixel].rgb);
        low = min(low, c);
        high = max(high, c);
    }
    if (peak == 0 || (center >= 0 && center <= 1 && peak < 0.1)) return;
    float4 clean = images[push.out][id.xy];
    // Where the samples agree on one hue, the old colour is what lies outside their range. Between two hues that range
    // says nothing, and brightness only clamps at edges where the samples agree on it.
    if (all(high.yz - low.yz <= 0.04))
    {
        float3 sides = to_sides(clean.rgb);
        sides.yz = clamp(sides.yz, low.yz - 0.001, high.yz + 0.001);
        if (!(center > 1 && count >= 13) && all(high - low <= 0.04)) sides.x = clamp(sides.x, low.x - 0.001, high.x + 0.001);
        clean.rgb = max(0, from_sides(sides));
    }
    // Inside a changed surface the network can stay a little below the new colour for a few pictures. Lift it towards the
    // samples, never down, so noise cannot darken it.
    if (center > 1 && count >= 13)
    {
        mean /= count;
        clean.rgb *= clamp(luminance(mean) / max(luminance(clean.rgb), 0.001), 1.0, 1.10);
    }
    images[push.out][id.xy] = clean;
}
