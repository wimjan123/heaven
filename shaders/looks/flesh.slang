// Wet and pink: teeth and gums, a tongue, the inner corner of an eye and the tears along its lid.
import look;
import looks.threads;

struct Flesh : ILook
{
    Tex color_map;
    Tex normal_map;
    // Specular, roughness and metal.
    Tex masks;
    float3 color; // 1 1 1
    float rough; // 0.3
    float specular; // 0.5
    // Millimetres that light travels in it.
    float scatter; // 1
    float coat; // 0
    // Small bumps for something without a map, in millimetres.
    float bumps; // 0

    Surface look(Spot spot)
    {
        Surface surface = Surface.of(spot);
        surface.model = SKIN;
        surface.color = color * (color_map.given() ? spot.read(color_map).rgb : 1.0);
        surface.rough = rough;
        surface.specular = specular;
        surface.scatter = scatter;
        surface.coat = coat;
        if (masks.given())
        {
            float3 read = spot.read(masks).rgb;
            surface.specular *= read.r;
            surface.rough *= read.g;
        }
        if (normal_map.given()) surface.normal = spot.bump(spot.read(normal_map).xy);
        if (bumps > 0 && spot.near) surface.normal = lean(spot, surface.normal, noise(spot.rest / (bumps * 1e-3)).yzw * 0.35);
        return surface;
    }
}
