// A colour under a clear hard layer: nail polish, a garnet, a black bead, a button.
import look;

struct Lacquer : ILook
{
    float3 color; // 0.008 0.005 0.013
    // What the layer adds when you look along it, as the depth of a stone does.
    float3 depth_color; // 0 0 0
    float rough; // 0.3
    float coat; // 1

    Surface look(Spot spot)
    {
        Surface surface = Surface.of(spot);
        float slant = 1.0 - saturate(dot(spot.normal, spot.view));
        surface.color = color + depth_color * square(1.0 - slant);
        surface.rough = rough;
        surface.coat = coat;
        return surface;
    }
}
