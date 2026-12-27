// Water that lies still or drifts, dark below and a mirror on top.
import looks.world;
import looks.wet;

struct Water : ILook
{
    Tex ripple_map;
    float3 color; // 0.011 0.016 0.021
    float rough; // 0.1
    float specular; // 0.25
    // Metres for one repeat of the ripples, and how steep they are.
    float tile; // 5
    float ripple; // 0.02
    // Metres a second that they drift, one layer against the other.
    float2 drift; // 0 0
    float drops; // 0

    Surface look(Spot spot)
    {
        Surface surface = Surface.of(spot);
        surface.color = color;
        surface.rough = rough;
        surface.specular = specular;
        float2 slope = layer(spot, 1, drift * spot.seconds);
        if (any(drift != 0)) slope = slope * 0.6 + layer(spot, 0.37, -drift.yx * 1.7 * spot.seconds) * 0.6;
        surface.normal = spot.bend(float3(slope * ripple, 1));
        float falls = drops * (spot.outside == nullptr ? 1 : spot.outside.rain);
        if (spot.near && falls > 0) surface.normal = normalize(surface.normal + float3(rings(spot.at.xy, spot.seconds, falls, max(length(spot.across), length(spot.down))), 0));
        if (spot.near && spot.ripples != nullptr)
        {
            // What goes by leaves waves, and foam that breaks up.
            float3 wave = spot.ripples.read(spot.at);
            // No small wave gets steeper than this. One that did would mirror the moon as a white patch.
            float2 lean = wave.xy / (1 + length(wave.xy) / 0.1);
            surface.normal = normalize(surface.normal + float3(-lean, 0));
            float2 grain = layer(spot, 0.11, drift * 0.6 * spot.seconds) + 0.5 * layer(spot, 0.043, -drift.yx * spot.seconds);
            float foam = saturate(wave.z * 1.5 - 0.35 + 6 * length(grain) * wave.z) * wave.z;
            surface.color = lerp(surface.color, 0.5, foam * 0.85);
            surface.rough = lerp(surface.rough, 0.75, foam);
        }
        return surface;
    }

    float2 layer(Spot spot, float share, float2 moved)
    {
        float size = 1 / (tile * share);
        return slope_of(ripple_map.sample((spot.uv + moved) * size, spot.uv_across * size, spot.uv_down * size).xy);
    }
}
