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
        // Only where all neighbours changed as well. An edge keeps its real motion, so neither it nor an untouched object in front
        // is rebuilt from one jittered sample. The pass after the network takes care of edges.
        bool inside = true;
        for (int y = -1; y <= 1; y++) for (int x = -1; x <= 1; x++)
        {
            int2 near = clamp(int2(id.xy) + int2(x, y), 0, int2(frame.size) - 1);
            if (textures[push.diffuse][near].a <= 1) inside = false;
        }
        // As in gather.moved, an off-screen previous position means there is no history here. A small step of a fade does this on
        // alternating halves, so the colour follows without a full reset every picture.
        if (mark < 0 || (inside && (mark > 1.1 || ((id.x + id.y + frame.number) & 1) == 0)))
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
    // Inside a changed surface the network can stay a little below the new colour for a few pictures. Lift it towards the
    // samples, never down, so noise cannot darken it.
    if (center > 1 && count >= 13)
    {
        float4 clean = images[push.out][id.xy];
        mean /= count;
        images[push.out][id.xy] = float4(clean.rgb * clamp(luminance(mean) / max(luminance(clean.rgb), 0.001), 1.0, 1.10), clean.a);
        return;
    }
    // Along an edge of one hue, the old colour is what lies outside the colours of the samples now. Between two hues that range
    // says nothing, and brightness only counts where the samples agree on it.
    if (any(high.yz - low.yz > 0.04)) return;
    float4 clean = images[push.out][id.xy];
    float3 corrected = clamp(to_sides(clean.rgb), low - 0.001, high + 0.001);
    if (any(high - low > 0.04)) corrected.x = to_sides(clean.rgb).x;
    images[push.out][id.xy] = float4(max(0, from_sides(corrected)), clean.a);
}
