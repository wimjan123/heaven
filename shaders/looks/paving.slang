// Rain-dark slate with a film of water, sharpest where somebody lies on it.
import looks.world;
import looks.wet;

struct Paving : ILook
{
    Tex color_map;
    Tex rough_map;
    Tex normal_map;
    // How wet each place is, for the whole floor and finer for one part of it.
    Tex wet_map;
    Tex near_map;
    Tex noise_map;
    Tex grain_normal;
    // Lowest corner of each map on the ground, and its size, in metres.
    float4 wet_at; // 0 0 1 1
    float4 near_at; // 0 0 1 1
    float relief; // 0.69
    float grain; // 0.037
    float grain_scale; // 185
    float film_rough; // 0.135
    // How many drops a square metre gets each second, and how hard they strike.
    float drops; // 0

    Surface look(Spot spot)
    {
        Wetness wet = Wetness.of(spot, wet_map, wet_at, near_map, near_at);
        float2 fine = spot.at.xy * float2(1, -1) * grain_scale / CYCLES;
        float2 fine_across = spot.across.xy * float2(1, -1) * grain_scale / CYCLES, fine_down = spot.down.xy * float2(1, -1) * grain_scale / CYCLES;
        float speck = noise_map.sample(fine, fine_across, fine_down).r * 0.6 + 0.2;
        float film = lerp(0.55, 0.04, ramp(wet.mask.r, 0.31, 0.59));

        float falls = drops;
        float3 tint = lerp(float3(0.36, 0.52, 0.79), float3(1.08, 1.35, 1.68), ramp(wet.mask.r, 0.27, 0.72));
        if (spot.outside != nullptr)
        {
            falls *= spot.outside.rain;
            // Puddles go last, and in a storm they reach further up the stone.
            film *= lerp(0.1, 1, saturate(spot.outside.pools)) * lerp(0.4, 1, spot.outside.wet);
            film = lerp(film, 1, saturate(spot.outside.pools - 1) * (1 - ramp(wet.mask.r, 0.5, 0.85)));
            tint = lerp(tint, float3(1.25, 1.38, 1.55), 0.65 * (1 - spot.outside.wet));
        }

        Surface surface = Surface.of(spot);
        surface.color = spot.read(color_map).rgb * tint * lerp(float3(0.61, 0.62, 0.65), float3(1.3, 1.3, 1.32), ramp(speck, 0.34, 0.66));
        surface.rough = lerp(spot.read(rough_map).r * lerp(0.135, 0.49, ramp(wet.mask.g, 0.35, 0.64)), film_rough, film);
        float2 slope = slope_of(spot.read(normal_map).xy) * relief;
        if (spot.near) slope += slope_of(grain_normal.sample(fine, fine_across, fine_down).xy) * grain;
        surface.normal = spot.bend(float3(slope, 1));
        if (spot.near && falls > 0 && spot.normal.z > 0.7)
        {
            // Rings only live where water stands on the stone.
            float2 lean = rings(spot.at.xy, spot.seconds, falls, max(length(spot.across), length(spot.down))) * film * 0.6;
            surface.normal = normalize(surface.normal + float3(lean, 0));
        }
        return surface;
    }
}
