// From light to a picture for a screen.
import table;

struct Push
{
    uint from, bloom, out;
    float2 size;
    float bloom_share;
    float contrast;
    float saturation;
    float vignette;
    float3 tint;
    float lids;
    float seconds;
    float grain;
    // Colour table index, side length and exposure range in stops.
    uint look;
    float side, low, high;
}
[[vk::push_constant]] Push push;

// Apply the display curve last. The lookup table already contains the output transform.
float3 film(float3 color)
{
    color = max(lerp(luminance(color), color, push.saturation), 0);
    float3 stops = (log2(max(color, 1e-6) / 0.18) * push.contrast - push.low) / (push.high - push.low);
    return volumes[push.look].SampleLevel(samplers[CLAMP], (saturate(stops) * (push.side - 1) + 0.5) / push.side, 0).rgb;
}

[shader("compute")]
[numthreads(8, 8, 1)]
void finish(uint3 id : SV_DispatchThreadID)
{
    if (any(float2(id.xy) >= push.size)) return;
    float2 uv = (float2(id.xy) + 0.5) / push.size;
    float3 color = textures[push.from][id.xy].rgb;
    if (push.bloom != NONE) color = lerp(color, textures[push.bloom].SampleLevel(samplers[CLAMP], uv, 0).rgb, push.bloom_share);
    float2 side = (uv - 0.5) * float2(push.size.x / push.size.y, 1.0);
    color *= push.tint / square(1.0 + push.vignette * dot(side, side));
    color = film(color);
    // Less than one step of eight bits, so that dark walls have no bands.
    Dice dice = Dice.roll(id.xy, uint(push.seconds * 60.0), 7);
    color += (dice.next() + dice.next() - 1.0) * (1.0 / 255.0 + push.grain * (1.0 - luminance(color)));
    images[push.out][id.xy] = float4(saturate(color), 1);
}
