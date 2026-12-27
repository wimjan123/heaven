// Bright things spill over. Down through smaller and smaller pictures, and softly back up.
import table;

struct Push
{
    uint from, out;
    float2 size;
    float share;
    uint up;
}
[[vk::push_constant]] Push push;

[shader("compute")]
[numthreads(8, 8, 1)]
void bloom(uint3 id : SV_DispatchThreadID)
{
    if (any(float2(id.xy) >= push.size)) return;
    float2 uv = (float2(id.xy) + 0.5) / push.size;
    float2 step = (push.up != 0 ? 0.5 : 0.25) / push.size;
    float3 sum = 0;
    if (push.up == 0)
    {
        // Four soft samples, each held back when it is far brighter than the rest, or a glint would flicker.
        float total = 0;
        for (int i = 0; i < 4; i++)
        {
            float2 side = float2((i & 1) != 0 ? 1.0 : -1.0, (i & 2) != 0 ? 1.0 : -1.0);
            float3 color = textures[push.from].SampleLevel(samplers[CLAMP], uv + side * step * 2.0, 0).rgb;
            float weight = 1.0 / (1.0 + luminance(color) * push.share);
            sum += color * weight;
            total += weight;
        }
        images[push.out][id.xy] = float4(sum / total, 1);
        return;
    }
    for (int y = -1; y <= 1; y++)
        for (int x = -1; x <= 1; x++)
            sum += textures[push.from].SampleLevel(samplers[CLAMP], uv + float2(x, y) * step * 2.0, 0).rgb * float((2 - abs(x)) * (2 - abs(y))) / 16.0;
    images[push.out][id.xy] = float4(lerp(images[push.out][id.xy].rgb, sum, push.share), 1);
}
