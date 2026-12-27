// Lit windows of small panes with lead between them.
import looks.world;

struct Leaded : ILook
{
    // How far each place is from the lead, for large cells in red and small ones in green.
    Tex lead_map;
    // Lowest corner of the map and its size, in metres.
    float4 lead_at; // 0 0 1 1
    float small_cells; // 0
    float3 color_a; // 0.05 0.02 0.01
    float3 color_b; // 1 0.46 0.19
    float glow_low; // 0
    float glow_high; // 0
    // Which share of the two, for windows that are not all as bright.
    float bay; // 0.5
    float rough; // 0.4
    float metal; // 0

    Surface look(Spot spot)
    {
        float2 there = (float2(spot.uv.x, 1 - spot.uv.y) - lead_at.xy) / lead_at.zw;
        float2 flip = float2(1, 1) / lead_at.zw;
        float2 read = lead_map.sample(saturate(float2(there.x, 1 - there.y)), spot.uv_across * flip, spot.uv_down * flip).rg;
        Surface surface = Surface.of(spot);
        surface.color = lerp(color_a, color_b, ramp(lerp(read.r, read.g, small_cells) * 0.15, 0.012, 0.124));
        surface.glow = surface.color * lerp(glow_low, glow_high, bay);
        surface.rough = rough;
        surface.metal = metal;
        return surface;
    }
}
