// Leather, smooth or worn: pores, creases, and pale places where it was rubbed.
import look;
import looks.threads;
import looks.art;

struct Leather : ILook
{
    Tex color_map;
    Tex normal_map;
    // Occlusion, roughness and where it is wet.
    Tex surface_map;
    // The same for a piece of the library, where the cloth says how rough it is: only the shade of the folds.
    Tex sheet_map;
    float3 color; // 0.014 0.011 0.014
    float rough; // 0.38
    float specular; // 0.5
    // Millimetres from pore to pore, and how deep they are.
    float grain; // 1.1
    float grain_depth; // 0.35
    // Centimetres from crease to crease, and how deep they are.
    float crease; // 3
    float crease_depth; // 0.25
    // How much lighter rubbed places are, and how much of it is rubbed.
    float faded; // 1.6
    float worn; // 0.3
    float wet; // 0
    // Polish on top.
    float coat; // 0
    // Artwork that lies on it, see looks/art.slang.
    Tex art;
    float art_inks; // 1
    float art_way; // 0
    float2 art_at; // 0 0
    float2 art_size; // 0.2 0.2
    float3 art_one; // 0.7 0.7 0.65
    float3 art_two; // 0.3 0.02 0.03
    float3 art_three; // 0.1 0.1 0.1
    float2 art_patch; // 0 0
    float art_round; // 0
    float3 art_ground; // 0.01 0.01 0.01
    float3 art_edge; // 0.01 0.01 0.01
    float art_worn; // 0.3

    Surface look(Spot spot)
    {
        Surface surface = Surface.of(spot);
        surface.color = color * (color_map.given() ? spot.read(color_map).rgb : 1.0);
        surface.rough = rough;
        surface.specular = specular;
        surface.coat = coat;
        if (normal_map.given()) surface.normal = spot.bump(spot.read(normal_map).xy);
        if (surface_map.given())
        {
            float3 read = spot.read(surface_map).rgb;
            float damp = saturate(read.b * wet);
            surface.occlusion = read.r;
            surface.color *= lerp(1.0, 0.52, damp) * lerp(1.0, read.r, 0.35);
            surface.rough = lerp(read.g, min(read.g, 0.3), damp);
        }
        Laid laid = {};
        bool drawn = art.given();
        if (drawn)
        {
            Art it = { art, art_inks, art_way, art_at, art_size, art_one, art_two, art_three, art_patch, art_round, art_ground, art_edge, art_worn };
            laid = lay(spot, it);
            surface.color = lerp(surface.color, laid.color, laid.cover);
        }
        if (sheet_map.given())
        {
            float shade = spot.read(sheet_map).r;
            surface.occlusion = shade;
            surface.color *= lerp(1.0, shade, 0.35);
        }
        // A bounced ray only wants to know about the colour.
        if (!spot.near) return surface;
        float pixel = spot.pixel();
        float3 slope = 0;
        float rubbed = 0;
        if (crease_depth > 0 || worn > 0)
        {
            float size = crease * 0.01;
            // Longer than wide, the way a hide folds.
            float3 p = spot.rest / (size * float3(1.0, 1.0, 0.6));
            float4 broad = cloud(p, pixel / size), fold = cloud(p * 1.7 + broad.yzw * 0.25, pixel / size * 1.7), fine = cloud(p * 5.3 + fold.yzw * 0.2, pixel / size * 5.3);
            // A line where the noise crosses its middle. Folds come in bundles, and in between the hide is nearly smooth.
            float bundle = smoothstep(0.42, 0.7, broad.x);
            float line = 1.0 - abs(2.0 * fold.x - 1.0), sharp = pow(saturate(line), 5.0) * bundle;
            float thin = pow(saturate(1.0 - abs(2.0 * fine.x - 1.0)), 5.0) * (0.35 + 0.65 * bundle);
            slope -= sign(1.0 - 2.0 * fold.x) * fold.yzw * (sharp * crease_depth * 0.8);
            slope -= sign(1.0 - 2.0 * fine.x) * fine.yzw * (thin * crease_depth * 0.45);
            slope += broad.yzw * (crease_depth * 0.2);
            surface.occlusion *= 1.0 - (0.25 * sharp + 0.15 * thin) * saturate(crease_depth);
            rubbed = smoothstep(1.0 - worn, 1.3 - worn, broad.x + 0.25 * (line - 0.5));
        }
        float near = spot.near ? 1.0 - smoothstep(0.15, 0.6, pixel / (grain * 1e-3)) : 0;
        if (near > 0 && grain_depth > 0)
        {
            // Little pads with a groove between them.
            float3 p = spot.rest / (grain * 1e-3);
            int3 cell = int3(floor(p));
            float first = 9, second = 9;
            float3 to_first = 0, to_second = 0;
            for (int x = -1; x <= 1; x++) for (int y = -1; y <= 1; y++) for (int z = -1; z <= 1; z++)
            {
                int3 c = cell + int3(x, y, z);
                float3 way = p - (float3(c) + chances(c));
                float d = dot(way, way);
                if (d < first) { second = first; to_second = to_first; first = d; to_first = way; }
                else if (d < second) { second = d; to_second = way; }
            }
            float gap = sqrt(second) - sqrt(first), groove = 1.0 - smoothstep(0.0, 0.35, gap);
            slope += (to_first / max(sqrt(first), 1e-5) - to_second / max(sqrt(second), 1e-5)) * (-groove * grain_depth * 0.5 * near);
            surface.occlusion *= 1.0 - 0.4 * groove * near * saturate(grain_depth);
            surface.rough *= 1.0 + 0.25 * groove * near;
        }
        float bare = drawn ? 1.0 - laid.hides : 1.0;
        surface.color *= lerp(1.0, faded, rubbed * bare);
        surface.rough = saturate(surface.rough + 0.16 * rubbed + 0.05 * grain_depth * (1.0 - near));
        surface.normal = lean(spot, surface.normal, slope * bare);
        if (drawn)
        {
            surface.rough = lerp(surface.rough, laid.rough, laid.cover);
            surface.specular = lerp(surface.specular, laid.specular, laid.cover);
            surface.occlusion *= laid.occlusion;
            surface.normal = normalize(surface.normal - laid.slope);
            surface.coat *= bare;
        }
        return surface;
    }
}
