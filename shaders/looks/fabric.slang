// Woven and knitted cloth: threads up close, and the right sheen from afar.
import look;
import looks.threads;
import looks.prints;
import looks.art;

struct Fabric : ILook
{
    // Maps that were painted for it. Without them the whole look comes from the numbers below.
    Tex color_map;
    Tex normal_map;
    // Occlusion, roughness and where it is wet.
    Tex surface_map;
    // The same for a piece of the library, where the cloth says how rough it is: only the shade of the folds.
    Tex sheet_map;
    float3 color; // 0.02 0.02 0.02
    // The crosswise threads, against the lengthwise ones.
    float3 weft; // 1 1 1
    // 0 plain, 1 twill, 2 denim, 3 satin, 4 knit.
    float weave; // 0
    // Millimetres from thread to thread, and how deep it lies between them.
    float thread; // 0.7
    float relief; // 0.5
    // How dark the holes between the threads are.
    float gaps; // 0.6
    float rough; // 0.85
    float specular; // 0.25
    // Short fibres that stand up and catch light along the edge.
    float fuzz; // 0.15
    // Felted wool: fibres that hide the weave in patches.
    float felt; // 0
    // Yarn of many shades: how much one thread differs from the next.
    float melange; // 0.3
    // How much the slanting ribs of twill and denim stand out.
    float ribs; // 0.2
    // Crushed pile of velvet, lying one way here and another there.
    float crush; // 0
    // How much lighter worn places are, how much of it is worn, and how large those places are in metres.
    float faded; // 1
    float worn; // 0.3
    float3 worn_size; // 0.05 0.05 0.12
    float wet; // 0
    // Light that comes through from behind.
    float through; // 0
    // A checked pattern: its size in metres, 0 for none, and what the lines do to the colour.
    float check; // 0
    float3 check_color; // 1 1 1
    // A print along the pattern that a piece was cut from: which one (looks/prints.slang), its size in metres and its colour.
    float print; // 0
    float2 print_size; // 0.01 0.01
    float3 print_color; // 0 0 0
    // 1 for a print that lies on its side, such as level stripes.
    float print_level; // 0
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
        float pixel = spot.pixel();
        surface.color = color * (color_map.given() ? spot.read(color_map).rgb : 1.0);
        surface.rough = rough;
        surface.specular = specular;
        surface.fuzz = fuzz;
        surface.through = through;
        if (normal_map.given()) surface.normal = spot.bump(spot.read(normal_map).xy);
        if (surface_map.given())
        {
            float3 read = spot.read(surface_map).rgb;
            float damp = saturate(read.b * wet);
            surface.occlusion = read.r;
            surface.color *= lerp(1.0, 0.52, damp) * lerp(1.0, read.r, 0.35);
            surface.rough = lerp(read.g, min(read.g, 0.6), damp);
            surface.fuzz *= 1.0 - damp;
        }
        if (print > 0)
        {
            float2 at = spot.uv1;
            if (print_level > 0)
            {
                panel(at);
                at = at.yx;
            }
            surface.color = lerp(surface.color, print_color, printed(at, uint(print), print_size, pixel));
        }
        if (check > 0)
        {
            // Wide and narrow bands both ways, softened over a pixel.
            float2 p = (abs(spot.rest_normal.x) > 0.7 ? spot.rest.yz : spot.rest.xz) / check;
            float soft = pixel / check + 0.01;
            float2 wide = smoothstep(0.25 + soft, 0.25 - soft, abs(frac(p) - 0.5)), thin = smoothstep(0.03 + soft, 0.03 - soft, abs(frac(p + 0.5) - 0.5));
            surface.color *= lerp(1.0, check_color, saturate(dot(wide, 0.35.xx) + dot(thin, 0.5.xx)));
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
        Woven cloth = woven(spot, thread * 1e-3, uint(weave));
        float bare = drawn ? 1.0 - laid.hides : 1.0;
        float3 slope = cloth.slope * (relief * bare);
        float top = cloth.top;
        if (felt > 0 && spot.near)
        {
            // Fibres lie across the threads every which way, in clumps of a few millimetres.
            float4 nap = cloud(spot.rest / 0.0035, pixel / 0.0035);
            float hidden = saturate(felt * (0.45 + nap.x));
            slope = slope * (1.0 - hidden) + nap.yzw * (0.2 * felt * (1.0 - smoothstep(0.0006, 0.002, pixel)));
            top = lerp(top, 0.1 + nap.x, hidden);
        }
        surface.color *= lerp(1.0, lerp(weft, 1.0, cloth.warp) * (1.0 + melange * (cloth.yarn - 0.5) * 2.0), bare);
        surface.color *= 1.0 + ribs * bare * (cloth.rib - 0.5) * 2.0;
        // Threads are brighter than the holes, and by just as much on average as when they are too fine to see.
        surface.color *= lerp(1.0, 0.4 + top, gaps * bare);
        surface.occlusion *= lerp(1.0, saturate(0.45 + top), gaps * bare * cloth.seen);

        if (faded != 1.0 || crush > 0)
        {
            float4 patch = cloud(spot.rest / worn_size, pixel / min(worn_size.x, worn_size.z));
            float light = smoothstep(1.0 - worn, 1.35 - worn, patch.x + 0.25 * (top - 0.6));
            surface.color *= lerp(1.0, faded, light * bare);
            // Pile that lies down turns its side to you and loses its bloom.
            slope += patch.yzw * (crush * 0.35);
            surface.fuzz *= lerp(1.0, 0.35 + 1.3 * patch.x, saturate(crush));
        }
        surface.normal = lean(spot, surface.normal, slope);
        if (drawn)
        {
            surface.rough = lerp(surface.rough, laid.rough, laid.cover);
            surface.specular = lerp(surface.specular, laid.specular, laid.cover);
            surface.occlusion *= laid.occlusion;
            surface.normal = normalize(surface.normal - laid.slope);
            surface.fuzz *= bare;
        }
        // Slopes that are too fine to see still spread the shine.
        surface.rough = saturate(surface.rough + 0.12 * relief * (1.0 - cloth.seen));
        return surface;
    }
}
