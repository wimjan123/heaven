// Glass overhead with the night, the rain and now and then somebody's footsteps on it.
import looks.world;

struct Night : ILook
{
    Tex noise_map;
    float3 color_a; // 0.012 0.045 0.13
    float3 color_b; // 0.16 0.36 0.72
    float3 tint; // 0.004 0.005 0.007
    float glow; // 0.4
    float rough; // 0.15
    float2 across; // 2.6 7
    float2 fade; // 0.28 0.74
    // The size of the cells that drops fall in, and how far they bend the glass.
    float cell; // 0.16
    float drops; // 0.35
    // Seconds between two people, and how dark they are.
    float every; // 34
    float walkers; // 0.8

    Surface look(Spot spot)
    {
        float2 lean = 0;
        float shine = 0;
        if (spot.near)
        {
            for (int layer = 0; layer < 3; layer++)
            {
                float size = cell * (1 + 0.63 * layer);
                float2 at = spot.uv / size + layer * 17.3;
                for (int i = -1; i <= 1; i++) for (int j = -1; j <= 1; j++)
                {
                    float2 which = floor(at) + float2(i, j);
                    float3 h = frac(sin(float3(dot(which, float2(127.1, 311.7)), dot(which, float2(269.5, 183.3)), dot(which, float2(419.2, 371.9)))) * 43758.5453);
                    float age = spot.seconds * 0.85 + h.z * 31;
                    float3 g = frac(sin(float3(h.x + floor(age), h.y + floor(age) * 1.7, h.z) * 91.17) * 4375.85);
                    float t = frac(age);
                    float2 off = (at - which - 0.15 - 0.7 * g.xy) * size;
                    float d = max(length(off), 0.0004);
                    float ring = d - t * 0.11;
                    float wave = exp(-ring * ring / 0.00006) * (1 - t) * (1 - t);
                    lean += off / d * wave * sin(ring * 520);
                    shine += wave;
                }
            }
            lean *= drops;
        }
        float2 size = across / CYCLES;
        float n = noise_map.sample(spot.uv * size + float2(0, spot.seconds * 0.0021) + lean * 0.02, spot.uv_across * size, spot.uv_down * size).r * 0.6 + 0.2;
        Surface surface = Surface.of(spot);
        surface.color = tint;
        surface.rough = rough;
        surface.normal = spot.bend(float3(lean, 1));
        surface.glow = lerp(color_a, color_b, ramp(n, fade.x, fade.y)) * (glow + shine * 0.35 * glow) * passing(spot);
        return surface;
    }

    // Somebody who crosses the square: a shadow, and dark soles where a foot is down.
    float passing(Spot spot)
    {
        float n = floor(spot.seconds / every);
        float2 h = frac(sin(float2(n * 12.9898, n * 78.233 + 1)) * 43758.5453);
        float2 ahead = float2(cos(h.x * 2 * PI), sin(h.x * 2 * PI));
        float2 at = float2(dot(spot.uv, ahead), dot(spot.uv, float2(-ahead.y, ahead.x)) - (h.y - 0.5) * 1.5);
        float gone = frac(spot.seconds / every) * every * 1.2 - 2.6;
        float dark = 0.4 * (1 - smoothstep(0.05, 0.5, length(float2(at.x - gone, at.y * 0.8))));
        for (int i = 0; i <= 1; i++)
        {
            float pace = floor(gone / 0.68) + i, reach = gone - pace * 0.68;
            float down = smoothstep(-0.42, -0.26, reach) * (1 - smoothstep(0.4, 0.6, reach));
            float foot = frac(pace / 2) > 0.25 ? 0.09 : -0.09;
            dark = max(dark, down * 0.9 * (1 - smoothstep(0.75, 1.2, length(float2(at.x - pace * 0.68, at.y - foot) / float2(0.145, 0.052)))));
        }
        return 1 - dark * walkers;
    }
}
