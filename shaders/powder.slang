// Snow that settles on people. It lies on what looks up under the open sky, in lumps that belong to the cloth and the hair and so go along
// with them. On skin it melts.
import table;
import frame;
import look;
import trace;

float lump(int3 cell)
{
    uint3 it = uint3(cell);
    uint x = it.x * 1597334677u ^ it.y * 3812015801u ^ it.z * 2798796415u;
    x = (x ^ x >> 15) * 2246822519u;
    return float((x ^ x >> 13) & 0xffff) / 65535.0;
}

float lumps(float3 at)
{
    int3 cell = int3(floor(at));
    float3 t = frac(at);
    t = t * t * (3 - 2 * t);
    float4 low = float4(lump(cell), lump(cell + int3(1, 0, 0)), lump(cell + int3(0, 1, 0)), lump(cell + int3(1, 1, 0)));
    float4 high = float4(lump(cell + int3(0, 0, 1)), lump(cell + int3(1, 0, 1)), lump(cell + int3(0, 1, 1)), lump(cell + int3(1, 1, 1)));
    float4 mid = lerp(low, high, t.z);
    float2 side = lerp(mid.xz, mid.yw, t.x);
    return lerp(side.x, side.y, t.y);
}

Surface powdered(Frame *frame, Surface it, Spot spot, bool hair)
{
    if (it.model == SKIN || it.model == EYE) return it;
    float much = frame.powder, share;
    if (hair)
    {
        // Tufts of a few strands, thickest at their tips.
        float3 root = spot.local;
        float tuft = lumps(root * 70) * 0.55 + lumps(root * 260) * 0.45;
        share = smoothstep(0.62, 0.36, tuft + 0.45 * (1 - much)) * smoothstep(0.15, 0.55, spot.uv.y);
    }
    else
    {
        float up = saturate(it.normal.z * 1.15 - 0.12);
        float n = lumps(spot.rest * 38) * 0.36 + lumps(spot.rest * 130) * 0.36 + lumps(spot.rest * 420) * 0.28;
        share = smoothstep(0.0, 0.24, up * lerp(0.45, 1.08, much) - n * 0.95);
        // Single flakes hold on to steep cloth as well.
        share = max(share, step(0.93 - 0.05 * much, lumps(spot.rest * 420)) * saturate(it.normal.z * 0.7 + 0.45) * much);
    }
    if (share < 0.02) return it;
    Dice dice = { 1 };
    if (blocked(frame, spot.at + float3(0, 0, 0.015), float3(0, 0, 1), 40.0, SEEN | SHADOWS | ROOFS, dice)) return it;
    it.color = lerp(it.color, float3(0.80, 0.83, 0.87), share);
    it.rough = lerp(it.rough, 0.85, share);
    it.metal *= 1 - share;
    it.coat *= 1 - share;
    it.through *= 1 - share;
    it.specular = lerp(it.specular, 0.35, share);
    it.occlusion = lerp(it.occlusion, 1, share);
    if (!hair)
    {
        float3 q = spot.rest * 130;
        float3 rough = float3(lumps(q), lumps(q + 17.3), lumps(q + 41.9)) - 0.5;
        it.normal = normalize(it.normal + rough * (0.7 * share));
    }
    return it;
}
