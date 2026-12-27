// A scan of stone as it is, for buildings further away.
import looks.world;

struct Scan : ILook
{
    Tex color_map;
    Tex rough_map;
    Tex normal_map;
    float3 tint; // 1 1 1
    // Metres for one repeat.
    float tile; // 1
    float2 rough; // 0.225 0.51
    float relief; // 1

    Surface look(Spot spot)
    {
        Tiled scan = Tiled.of(spot, 1 / tile);
        Surface surface = Surface.of(spot);
        surface.color = scan.read(color_map).rgb * tint;
        surface.rough = lerp(rough.x, rough.y, saturate((scan.read(rough_map).r * 0.5 - 0.21) / 0.32));
        surface.normal = spot.bend(float3(scan.slope(normal_map) * relief, 1));
        return surface;
    }
}
