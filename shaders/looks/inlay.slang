// Metal let into wet paving. Its verdigris follows the same water as the stone beside it.
import looks.world;
import looks.wet;

struct Inlay : ILook
{
    Tex wet_map;
    Tex near_map;
    Tex noise_map;
    Tex grain_normal;
    float4 wet_at; // 0 0 1 1
    float4 near_at; // 0 0 1 1
    float3 color_a; // 0.1 0.1 0.1
    float3 color_b; // 0.1 0.1 0.1
    float grain_scale; // 91
    float2 fade; // 0.28 0.74
    float2 rough_fade; // 0.28 0.74
    float2 rough; // 0.2 0.4
    float2 speck; // 1 1
    float grain; // 0
    float metal; // 0

    Surface look(Spot spot)
    {
        float broad = Wetness.of(spot, wet_map, wet_at, near_map, near_at).mask.b;
        Tiled fine = Tiled.of(spot, grain_scale / CYCLES);
        Surface surface = Surface.of(spot);
        surface.color = lerp(color_a, color_b, ramp(broad, fade.x, fade.y)) * lerp(speck.x, speck.y, ramp(noise(noise_map, fine), 0.28, 0.74));
        surface.rough = lerp(rough.x, rough.y, ramp(broad, rough_fade.x, rough_fade.y));
        surface.metal = metal;
        if (spot.near && grain > 0) surface.normal = spot.bend(float3(fine.slope(grain_normal) * grain, 1));
        return surface;
    }
}
