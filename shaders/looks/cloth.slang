// Velvet, linen, knitwear and seat cloth: a colour that wanders a little or a printed repeat, threads up close, and fibres that
// catch the light at a low angle.
import looks.world;

struct Cloth : ILook
{
    Tex noise_map;
    Tex grain_normal;
    // A printed repeat. Its coordinates count repeats, and without it they are metres.
    Tex sheet;
    float3 color_a; // 0.1 0.1 0.1
    float3 color_b; // 0.1 0.1 0.1
    float3 fuzz; // 0.1 0.1 0.1
    float fuzz_much; // 0.3
    float scale; // 14
    float2 fade; // 0.28 0.74
    float rough; // 0.7
    float weave_scale; // 420
    float weave; // 0.1
    // Metres of one repeat of the sheet.
    float repeat; // 1

    Surface look(Spot spot)
    {
        // Threads finer than the picture turn into an even grey by themselves, because the maps are read with their mips.
        Tiled threads = Tiled.of(spot, (sheet.given() ? repeat : 1) * weave_scale / CYCLES);
        float fine = noise(noise_map, threads);
        float rim = pow(1 - saturate(dot(spot.view, spot.normal)), 3);
        Surface surface = Surface.of(spot);
        if (sheet.given()) surface.color = spot.read(sheet).rgb * lerp(0.84, 1.1, ramp(fine, 0.3, 0.7));
        else surface.color = lerp(color_a, color_b, ramp(noise(noise_map, Tiled.of(spot, scale / CYCLES)), fade.x, fade.y)) * lerp(0.82, 1.12, ramp(fine, 0.3, 0.7));
        surface.color += fuzz * rim * fuzz_much * 0.22;
        surface.rough = rough;
        surface.specular = 0.3;
        if (spot.near) surface.normal = spot.bend(float3(threads.slope(grain_normal) * weave, 1));
        return surface;
    }
}
