// Silver, brass and steel that somebody wears: bright where it is rubbed, dull and dark where nothing touches it.
import look;
import looks.threads;

struct Metal : ILook
{
    float3 color; // 0.75 0.73 0.7
    float rough; // 0.22
    // Dark patches of old silver, and what colour they have against the metal.
    float tarnish; // 0.35
    float3 tarnish_color; // 0.32 0.29 0.26
    // Small dents of a hammer or of years.
    float dents; // 0.08
    // A stud is smaller than a pixel from across a room and would go dark there. From afar this share of its colour is
    // always bright.
    float gleam; // 0

    Surface look(Spot spot)
    {
        Surface surface = Surface.of(spot);
        surface.color = color;
        surface.metal = 1;
        surface.rough = rough;
        surface.glow = color * gleam;
        // A bounced ray only wants to know about the colour.
        if (!spot.near) return surface;
        float pixel = spot.pixel();
        // Up close it can do without.
        surface.glow *= smoothstep(0.0002, 0.001, pixel);
        float4 old = cloud(spot.rest / 0.006, pixel / 0.006);
        float dull = smoothstep(0.45, 0.85, old.x) * tarnish;
        surface.color = color * lerp(1.0, tarnish_color, dull);
        surface.rough = saturate(rough + dull * 0.3 + (old.x - 0.5) * 0.08);
        float4 dent = noise(spot.rest / 0.0022);
        surface.normal = lean(spot, surface.normal, dent.yzw * (dents * (1.0 - smoothstep(0.0006, 0.002, pixel))));
        return surface;
    }
}
