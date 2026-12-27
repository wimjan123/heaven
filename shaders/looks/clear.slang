// Window glass. Its colour is the share of the light that comes through.
import looks.world;

struct Clear : ILook
{
    Tex normal_map;
    float3 tint; // 0.9 0.94 0.96
    // How much it mirrors when looked at straight.
    float facing; // 0.04
    float rough; // 0.05
    float3 glow; // 0 0 0

    Surface look(Spot spot)
    {
        Surface surface = Surface.of(spot);
        if (normal_map.given()) surface.normal = spot.bump(spot.read(normal_map).xy);
        surface.color = tint;
        surface.specular = facing / 0.08;
        surface.rough = rough;
        surface.glow = glow;
        return surface;
    }
}
