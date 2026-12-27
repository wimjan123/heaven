// First-person eyelid and smear effects.
import table;

struct Push
{
    uint from, to;
    float2 size;
    float lids, smear;
    // Only bring the picture over, so that the next step can read around in it.
    uint copy;
}
[[vk::push_constant]] Push push;

float3 seen(float2 uv) { return textures[push.from].SampleLevel(samplers[CLAMP], uv, 0).rgb; }

[shader("compute")]
[numthreads(8, 8, 1)]
void eyes(uint3 id : SV_DispatchThreadID)
{
    if (any(float2(id.xy) >= push.size)) return;
    if (push.copy != 0)
    {
        images[push.to][id.xy] = textures[push.from][id.xy];
        return;
    }
    float lids = push.lids, smear = push.smear;
    float2 spot = (float2(id.xy) + 0.5) / push.size, uv = spot * 2 - 1;
    // They close from above and below with a soft, slightly curved edge.
    float open = lids * 1.6 - 0.08 - 0.42 * uv.x * uv.x * saturate(2.2 * (1 - lids));
    float shut = smoothstep(open - 0.16, open + 0.05, abs(uv.y + 0.08 * (1 - lids)) + 1e-3);
    // What is on the eye bends and dulls the picture. It clears from 1 to 0, and slides down while it does.
    float2 drop = (spot - float2(0.4 - 0.03 * (1 - smear), 0.45 + 0.4 * (1 - smear))) / float2(0.2, 0.26 + 0.12 * (1 - smear));
    float wet = smoothstep(0, 1, smear) * smoothstep(0, 0.8, 1 - dot(drop, drop));
    float2 bend = wet * 0.011 * float2(sin(spot.y * 17 + spot.x * 5), cos(spot.x * 13 - spot.y * 4));
    float3 color = seen(spot + bend);
    color = lerp(color, color * 0.86 + 0.055, wet);
    // Closed lids let some light through, dark red and without shapes. So it is black in the dark, and a body leaning over dims it.
    float glow = 0;
    if (shut > 0)
    {
        for (int i = 0; i < 24; i++)
        {
            float turn = i * 2.39996, far = 0.24 * sqrt((i + 0.5) / 24);
            glow += dot(seen(saturate(spot + far * float2(cos(turn), sin(turn) * 1.6))), float3(0.3, 0.45, 0.25)) / 24;
        }
    }
    images[push.to][id.xy] = float4(lerp(color, glow * float3(0.75, 0.11, 0.045) * (1 - 0.3 * dot(uv, uv)), shut), 1);
}
