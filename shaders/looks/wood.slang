// Boards with a waving grain and open pores.
import looks.world;

struct Wood : ILook
{
    Tex noise_map;
    Tex grain_normal;
    float3 color_a; // 0.012 0.007 0.004
    float3 color_b; // 0.075 0.038 0.017
    // How often the grain repeats across and along a board of a metre.
    float across; // 26
    float along; // 2.2
    float wave; // 0.09
    float2 fade; // 0.32 0.68
    float2 rough; // 0.34 0.6
    float grain; // 0.16

    Surface look(Spot spot)
    {
        float slow = Tiled.of(spot, float2(1.7, 1.3) / CYCLES).read(noise_map).r - 0.5;
        float2 uv = spot.uv + slow * wave * float2(across > along ? 1 : 0, across <= along ? 1 : 0);
        float broad = noise(noise_map, Tiled.of(uv, spot, float2(across, along) / CYCLES));
        Tiled fine = Tiled.of(uv, spot, float2(across * 24, along * 9) / CYCLES);
        float pores = noise(noise_map, fine);
        float share = ramp(lerp(broad, pores, 0.42), fade.x, fade.y);
        Surface surface = Surface.of(spot);
        surface.rough = lerp(rough.x, rough.y, share);
        surface.color = lerp(color_a, color_b, share) * lerp(0.5, 1.12, ramp(pores, 0.34, 0.54));
        if (spot.near) surface.normal = spot.bend(float3(fine.slope(grain_normal) * float2(1, 0.12) * grain, 1));
        return surface;
    }
}
