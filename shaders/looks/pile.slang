// Velvet with a short, dense pile. It is dark where one looks into it, and lights up softly where it turns away and shows the side of
// its fibres. A hand that went over it leaves wide marks and no streaks.
import look;
import looks.threads;
import looks.prints;
import looks.art;

struct Pile : ILook
{
    Tex normal_map;
    // The shade of the folds.
    Tex sheet_map;
    float3 color; // 0.03 0.01 0.02
    float rough; // 0.78
    float specular; // 0.03
    float fuzz; // 0.16
    // How dark it is straight ahead, and how light along its edge.
    float deep; // 0.55
    float edge; // 2.5
    // How much the marks change its shade, and how large they are in metres.
    float marks; // 0.22
    float3 marks_size; // 0.15 0.15 0.24
    // As in fabric.slang.
    float print; // 0
    float2 print_size; // 0.01 0.01
    float3 print_color; // 0 0 0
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
        surface.color = color;
        surface.rough = rough;
        surface.specular = specular;
        surface.fuzz = fuzz;
        // The pile stands as high as a crease is deep, so what is sharp in the cloth below is soft on top.
        if (normal_map.given()) surface.normal = spot.bump(spot.read(normal_map).xy, 0.45);
        if (print > 0)
        {
            float2 at = spot.uv1;
            panel(at);
            if (print_level > 0) at = at.yx;
            surface.color = lerp(surface.color, print_color, printed(at, uint(print), print_size, pixel));
        }
        Laid laid = {};
        bool drawn = art.given();
        if (drawn)
        {
            Art it = { art, art_inks, art_way, art_at, art_size, art_one, art_two, art_three, art_patch, art_round, art_ground, art_edge, art_worn };
            laid = lay(spot, it);
            surface.color = lerp(surface.color, laid.color, laid.cover);
        }
        float shade = 1;
        if (sheet_map.given())
        {
            shade = spot.read(sheet_map).r;
            surface.occlusion = shade;
            surface.color *= lerp(1.0, shade, 0.35);
        }
        // Seen from anywhere it is about as light as this.
        if (!spot.near) return surface;
        float bare = drawn ? 1.0 - laid.hides : 1.0;
        // Which way the pile lies: one broad cloud, with nothing finer on top of it.
        float4 lies = noise(spot.rest / marks_size + 5.0);
        float mark = (smoothstep(0.2, 0.8, lies.x) - 0.5) * 2.0 * marks;
        float3 slope = lies.yzw * (marks * 0.35);
        // Ends of fibres, as long as they can be seen. They are lighter and darker, and have no relief: that would be leather.
        float fine = 1.0 - smoothstep(0.0001, 0.0005, pixel);
        if (fine > 0) surface.color *= 1.0 + 0.5 * (noise(spot.rest / 0.00032).x - 0.5) * fine * bare;
        surface.normal = lean(spot, surface.normal, slope * bare);
        float facing = saturate(dot(surface.normal, spot.view)), away = 1.0 - facing;
        // The sides of the fibres have more colour than their ends.
        float light = away * sqrt(away);
        float3 rich = surface.color * lerp(1.0, surface.color / max(max(surface.color.r, max(surface.color.g, surface.color.b)), 1e-4), 0.35 * light * bare);
        surface.color = lerp(surface.color, rich * lerp(deep, edge, light) * (1.0 + mark), bare);
        if (drawn)
        {
            surface.rough = lerp(surface.rough, laid.rough, laid.cover);
            surface.specular = lerp(surface.specular, laid.specular, laid.cover);
            surface.occlusion *= laid.occlusion;
            surface.normal = normalize(surface.normal - laid.slope);
            surface.fuzz *= bare;
        }
        return surface;
    }
}
