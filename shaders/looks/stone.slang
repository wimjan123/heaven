// Scanned stone with rain streaks, mineral runs and a damp foot.
import looks.world;

struct Stone : ILook
{
    Tex color_map;
    Tex rough_map;
    Tex normal_map;
    Tex weather;
    Tex grain_normal;
    float3 tint; // 1 1 1
    // Metres for one repeat of the scan.
    float tile; // 1
    float weather_across; // 16
    float weather_down; // 32
    // Height of the floor in metres. Stone near it is damp.
    float deck; // 0
    float relief; // 1
    float grain; // 0.12
    float grain_scale; // 310

    Surface look(Spot spot)
    {
        Tiled scan = Tiled.of(spot, 1 / tile);
        // Each copy of a bay gets its own stretch of weather. Parts that share an origin stay aligned.
        float2 size = 1 / float2(weather_across, weather_down);
        float2 there = spot.uv * size + frac(float2(spot.origin.x, -spot.origin.y) * 100 * float2(0.000618, 0.000414));
        float3 w = weather.sample(there, spot.uv_across * size, spot.uv_down * size).rgb * 0.6 + 0.2;
        float film = lerp(0.32, 0.028, ramp(w.g, 0.27, 0.68));
        float foot = spot.at.z - deck + w.r * 0.89;

        Surface surface = Surface.of(spot);
        surface.rough = lerp(scan.read(rough_map).r * lerp(0.31, 0.72, ramp(w.r, 0.33, 0.69)), 0.21, film);
        surface.color = scan.read(color_map).rgb * tint
                      * lerp(float3(0.39, 0.38, 0.35), 1, ramp(w.r, 0.29, 0.57))
                      * lerp(float3(0.46, 0.51, 0.59), float3(1.2, 1.18, 1.12), ramp(w.g, 0.3, 0.7))
                      * lerp(float3(0.47, 0.5, 0.5), 1, ramp(foot, 0.47, 1.2))
                      * lerp(float3(0.5, 0.51, 0.5), float3(1.05, 1.05, 1.04), ramp(w.b, 0.29, 0.49));
        float2 slope = scan.slope(normal_map) * relief;
        if (spot.near && grain_normal.given()) slope += Tiled.of(spot, grain_scale / CYCLES).slope(grain_normal) * grain;
        surface.normal = spot.bend(float3(slope, 1));
        return surface;
    }
}
