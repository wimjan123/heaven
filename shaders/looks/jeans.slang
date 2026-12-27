// Denim that somebody wore for years. It is lighter where a leg rubs, along the front of the thigh, on the knee and on the seat, and keeps
// its blue at the sides and in the seams. Places are on the body at rest: metres above the floor, and which way the cloth faces.
import look;
import looks.threads;
import looks.prints;
import looks.art;

struct Jeans : ILook
{
    Tex normal_map;
    // The shade of the folds.
    Tex sheet_map;
    float3 color; // 0.03 0.07 0.16
    float rough; // 0.86
    float specular; // 0.15
    float fuzz; // 0.05
    // How light a worn place gets, how much of it there is, and how much the creases at the hip show.
    float3 light; // 3.4 2.9 2.4
    float worn; // 0.8
    float whiskers; // 0.35
    // Millimetres from thread to thread, how deep it lies between them, and how pale the threads that cross are.
    float thread; // 0.5
    float relief; // 0.4
    float weft; // 0.5
    // How much one lengthwise yarn differs from the next.
    float slub; // 0.16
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
        if (normal_map.given()) surface.normal = spot.bump(spot.read(normal_map).xy);

        float3 at = spot.rest, out_of = spot.rest_normal;
        // From the inside it is as pale as the threads that cross.
        float front = smoothstep(0.35, 0.98, -out_of.y), back = smoothstep(0.45, 0.98, out_of.y);
        float thigh = exp(-square((at.z - 0.68) / 0.17)), knee = exp(-square((at.z - 0.46) / 0.085)), seat = exp(-square((at.z - 0.84) / 0.085)), calf = exp(-square((at.z - 0.25) / 0.14));
        float cloudy = noise(at / float3(0.10, 0.10, 0.19) + 7.0).x;
        // Above the hips it is a jacket or a shirt, and that wears everywhere a little.
        float rubbed = front * max(max(thigh, knee * 0.85), calf * 0.25) + back * max(seat * 0.7, calf * 0.2) + 0.22 * smoothstep(0.95, 1.15, at.z);
        rubbed = saturate(rubbed * (0.72 + 0.56 * cloudy) + 0.10 * cloudy);
        // Creases that fan out from between the legs, over the front of the hip.
        if (whiskers > 0 && front > 0 && at.z > 0.66 && at.z < 0.98)
        {
            float2 way = float2(abs(at.x) + 0.02, at.z - 0.80);
            float turn = atan2(way.y, way.x), far = length(way);
            float bend = noise(float3(turn * 4.0, far * 9.0, sign(at.x) * 3.0)).x;
            float line = 0.5 + 0.5 * cos(turn * 17.0 + bend * 3.0);
            float here = front * smoothstep(0.03, 0.08, far) * smoothstep(0.20, 0.12, far) * smoothstep(0.9, 0.5, abs(turn));
            rubbed = saturate(rubbed + whiskers * here * (line * line - 0.35));
        }
        // Dark cloth shows it as well, because the pale thread below comes out.
        surface.color = surface.color * lerp(1.0, light, rubbed * worn) + rubbed * worn * float3(0.016, 0.020, 0.026);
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
            // A seam and the bottom of a fold were never rubbed.
            surface.color *= lerp(1.0, shade, 0.6);
        }
        if (!spot.near) return surface;

        float bare = drawn ? 1.0 - laid.hides : 1.0;
        // Along the pattern that it was cut from. What is sewn on has none, and takes the way that it faces.
        bool cut = length(spot.uv1_across) + length(spot.uv1_down) > 0.2 * length(spot.across);
        float2 p = (cut ? spot.uv1 : abs(out_of.x) > 0.7 ? at.yz : at.xz) / (thread * 1e-3);
        float seen = 1.0 - smoothstep(0.12, 0.38, pixel / (thread * 1e-3));
        // The slanting ribs of three threads are there much longer than one thread is.
        float ribbed = 1.0 - smoothstep(0.13, 0.36, pixel / (thread * 3e-3));
        float rib = p.x + p.y * 0.5, share = frac(rib / 3.0);
        // Two parts blue thread that lies on top, and one part pale thread that shows between.
        float top = smoothstep(0.0, 0.12, share) * smoothstep(0.70, 0.56, share);
        float pale = weft * (1.0 - top);
        // It took some of the same dye, so on dark cloth it is dark as well.
        float3 across = saturate(surface.color * 2.1 + 0.018);
        surface.color = lerp(surface.color, across, bare * lerp(0.36 * weft, pale, ribbed));
        // A lengthwise yarn is thicker here and thinner there, so it takes more and less of the blue.
        float number = floor(p.x), along = p.y / 60.0;
        float yarn = lerp(chance(int3(int(number), int(floor(along)), 5)), chance(int3(int(number), int(floor(along)) + 1, 5)), smoothstep(0.0, 1.0, frac(along)));
        float broad = noise(float3(p.x / 5.0, p.y / 130.0, 3.0)).x;
        surface.color *= 1.0 + slub * bare * (2.0 * (yarn - 0.5) * seen + 1.2 * (broad - 0.5) * (1.0 - smoothstep(0.6, 2.4, pixel / (thread * 1e-3))));
        float2 slope = 0;
        // The rib is round, and each of its threads as well.
        float round_ = share < 0.63 ? cos(PI * share / 0.63) : -0.6 * cos(PI * (share - 0.63) / 0.37);
        slope += float2(1.0, 0.5) * round_ * 0.42 * ribbed;
        slope.x += sin(2.0 * PI * frac(p.x)) * -0.30 * seen;
        slope *= relief * bare;
        surface.occlusion *= lerp(1.0, 0.82 + 0.18 * top, ribbed * bare);
        if (cut)
        {
            float3 a = spot.across / max(dot(spot.across, spot.across), 1e-16), b = spot.down / max(dot(spot.down, spot.down), 1e-16);
            float3 right = normalize(a * spot.uv1_across.x + b * spot.uv1_down.x + 1e-9), up = normalize(a * spot.uv1_across.y + b * spot.uv1_down.y + 1e-9);
            surface.normal = normalize(surface.normal - (right * slope.x + up * slope.y));
        }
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

    static float square(float value) { return value * value; }
}
