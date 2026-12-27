// A phosphor trace follows the same beat as the bedside speaker. UV comes
// from the front glass, so the readout stays in perspective and in reflections.
import look;

struct Monitor : ILook
{
    Tex color_map;
    float3 color; // 1 1 1
    float rough; // 0.19
    float specular; // 0.14
    float glow_low; // 1
    float glow_high; // 1

    Surface look(Spot spot)
    {
        Surface surface = Surface.of(spot);
        float2 at = spot.uv;
        float3 ink = spot.read(color_map).rgb;
        float x = (at.x - 0.042) / 0.681;
        if (x > 0 && x < 1)
        {
            float now = (spot.seconds - 156.847) / 0.861;
            float age = frac(now / 5 + 0.77 - x);
            float t = frac(now + 0.5 - age * 5) - 0.5;
            float spike = 0.19 * bell(t + 0.193,0.036)
                - 0.21 * bell(t + 0.033,0.012)
                + 1.16 * bell(t,0.012) - 0.34 * bell(t - 0.031,0.012)
                + 0.299 * bell(t - 0.217,0.059);
            float z = 0.294 - 0.113 * spike + 0.003 * sin((now - age * 5) * 2.013);
            float p = 0.552 - 0.083 * (bell(t - 0.16,0.111) + 0.29 * bell(t - 0.40,0.086));
            float b = 0.779 - 0.032 * sin((now - age * 5) * 1.413);
            float after = (1.0 - smoothstep(0.947,0.978,age)) * (0.887+0.459*exp(-20*age));
            float line = max(length(spot.uv_down) * 0.81,0.003);
            ink += float3(0.138,1,0.368) * trace(at.y-z,line+0.0026*bell(t,0.028)) * after;
            ink += float3(0.095,0.75,1) * trace(at.y-p,line) * after;
            ink += float3(0.99,0.753,0.207) * trace(at.y-b,line) * after;
        }
        surface.color = ink * color;
        surface.rough = rough;
        surface.specular = specular;
        surface.glow = surface.color * 0.5 * (glow_high + glow_low);
        return surface;
    }
    float bell(float t, float s) { return exp(-t*t/(s*s)); }
    float trace(float d,float w) { return 1.0 - smoothstep(w*0.25,w*1.41,abs(d)); }
}
