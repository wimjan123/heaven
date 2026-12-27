// Something with one colour, or with the usual maps.
import look;
import looks.wet;

struct Plain : ILook
{
    Tex color_map;
    Tex normal_map;
    Tex rough_map;
    // Occlusion, roughness and metal in red, green and blue.
    Tex masks;
    float3 color; // 0.5 0.5 0.5
    float rough; // 0.6
    float metal; // 0
    float specular; // 0.5
    // Its own colour as light, this many times.
    float glow_low; // 0
    float glow_high; // 0
    // Which share of the two, for windows that are not all as bright.
    float bay; // 0.5
    float scale; // 1
    // How much the rough map counts, and light that comes through something as thin as a petal.
    float rough_times; // 1
    float through; // 0
    // Dry surfaces are lighter and rougher. Heavy rain forms pools.
    float soaks; // 0
    // What burns by the clock: 1 for a lamp that goes on as a whole, and 2 for windows that each have an hour of their own.
    float by_clock; // 0
    // Windows in the width and the height of its picture.
    float2 panes; // 0 0

    Surface look(Spot spot)
    {
        Surface surface = Surface.of(spot);
        if (normal_map.given()) surface.normal = spot.bump(spot.read(normal_map, scale).xy);
        surface.color = color * (color_map.given() ? spot.read(color_map, scale).rgb : 1.0);
        surface.rough = rough * (rough_map.given() ? spot.read(rough_map, scale).r * rough_times : 1.0);
        surface.through = through;
        surface.metal = metal;
        surface.specular = specular;
        surface.glow = surface.color * lerp(glow_low, glow_high, bay);
        if (masks.given())
        {
            float3 read = spot.read(masks, scale).rgb;
            surface.occlusion = read.r;
            surface.rough *= read.g;
            surface.metal = read.b;
        }
        if (spot.outside != nullptr)
        {
            if (soaks > 0) surface = weathered(surface, spot, soaks);
            if (by_clock == 1) surface.glow *= burns(spot.outside.lamps, own_hour(spot.origin));
            if (by_clock == 2) surface.glow *= burns(spot.outside.windows, own_hour(window_of(spot)));
        }
        return surface;
    }

    // One spot for all of a window, whichever part of it is looked at: the corner of its own part of the picture.
    float3 window_of(Spot spot)
    {
        if (panes.x <= 0) return floor(spot.at / float3(2.6, 2.6, 3.1)) * 3;
        float2 off = floor(spot.uv * panes) / panes - spot.uv;
        float2 a = spot.uv_across, b = spot.uv_down;
        float whole = a.x * b.y - a.y * b.x;
        if (abs(whole) < 1e-16) return 0;
        float2 steps = float2(off.x * b.y - off.y * b.x, a.x * off.y - a.y * off.x) / whole;
        return spot.at + spot.across * steps.x + spot.down * steps.y;
    }
}
