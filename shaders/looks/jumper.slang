// A thick knit: stitches that one can count, purl, ribs along the edges, and cables that stand up from it. Everything follows the
// pattern that the piece was cut from, so a column of stitches runs with the cloth and a stripe ends between two rows.
import look;
import looks.threads;
import looks.prints;
import looks.art;

struct Jumper : ILook
{
    Tex normal_map;
    // The shade of the folds.
    Tex sheet_map;
    float3 color; // 0.6 0.55 0.48
    float rough; // 0.93
    float specular; // 0.12
    // Soft fibres that stand up.
    float fuzz; // 0.32
    // A stitch, wide and high, in millimetres.
    float2 stitch; // 4.2 3.3
    // 1 for ribs all over, two stitches up and two down, and not only along the edges.
    float rib; // 0
    // How much one bit of yarn differs from the next.
    float melange; // 0.07
    // How dark it is between the stitches.
    float gaps; // 0.62
    // Loose wool around the stitches. The shape itself still supplies the ribs.
    float nap; // 0
    // As in fabric.slang.
    float print; // 0
    float2 print_size; // 0.01 0.01
    float3 print_color; // 0 0 0
    float print_level; // 0
    // How far the cables are from the middle of a panel, on both sides, and how wide each of them is, how long until it crosses again,
    // and how much purl lies beside it. Metres.
    float3 cable_front; // 9 9 9
    float3 cable_back; // 9 9 9
    float2 cable_sleeve; // 9 9
    float3 cable_size; // 0.044 0.062 0.014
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
        float2 p = spot.uv1;
        uint kind = panel(p);
        if (rib > 0) kind = 4;
        float2 size = stitch * 1e-3;
        // Single stitches go before a pixel holds half of one, and a cable stays much longer.
        float fine = spot.near ? 1.0 - smoothstep(0.16, 0.5, pixel / size.y) : 0.0, broad = spot.near ? 1.0 - smoothstep(0.25, 0.9, pixel / (kind == 4 ? size.x * 2.0 : cable_size.x * 0.2)) : 0.0;
        if (print > 0)
        {
            float2 at = p;
            // A row has one colour, up to the slanting edge of its stitches.
            float row = (floor(p.y / size.y - abs(frac(p.x / size.x) - 0.5) * 1.5) + 0.5) * size.y;
            at.y = lerp(p.y, row, step(0.5, fine));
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
        if (sheet_map.given())
        {
            float shade = spot.read(sheet_map).r;
            surface.occlusion = shade;
            surface.color *= lerp(1.0, shade, 0.35);
        }
        if (!spot.near) return surface;

        // The nearest cable on this panel. They lie on both sides of the middle, and turn away from it.
        float3 all = kind == 1 ? cable_front : kind == 2 ? cable_back : kind == 3 ? float3(cable_sleeve, 9) : float3(9, 9, 9);
        float side = p.x < 0 ? -1.0 : 1.0, off = 9, hand = side;
        for (int k = 0; k < 3; k++)
        {
            // One in the middle is there once, and does not turn around.
            bool once = all[k] < 0.004;
            float here = once ? p.x : abs(p.x) - all[k];
            if (abs(here) < abs(off)) { off = here; hand = once ? 1.0 : side; }
        }
        float bare = drawn ? 1.0 - laid.hides : 1.0;
        fine *= bare;
        broad *= bare;
        Yarn it = yarn(p, off, kind);
        float e = max(size.x * 0.05, pixel * 0.35);
        float here = height(p, off, kind, fine, broad);
        // `off` grows away from the middle.
        float2 slope = float2(height(p + float2(e, 0), off + e * hand, kind, fine, broad), height(p + float2(0, e), off, kind, fine, broad)) - here;
        slope = clamp(slope / e, -1.5, 1.5);
        float3 a = spot.across / max(dot(spot.across, spot.across), 1e-16), b = spot.down / max(dot(spot.down, spot.down), 1e-16);
        float3 right = a * spot.uv1_across.x + b * spot.uv1_down.x, up = a * spot.uv1_across.y + b * spot.uv1_down.y;
        surface.normal = normalize(surface.normal - (right * slope.x + up * slope.y));
        // Darker between the stitches, and by just as much on average when they are too fine to see.
        surface.color *= lerp(1.0, lerp(0.86, 0.42 + 0.68 * it.stitch, fine), gaps);
        surface.occlusion *= lerp(1.0, it.open, broad) * lerp(0.93, 0.55 + 0.6 * it.stitch, fine * gaps);
        surface.color *= lerp(1.0, 0.72 + 0.28 * it.open, broad);
        if (fine > 0)
        {
            // Yarn that is spun by hand: a stitch differs a little from the next, and fibres run along it.
            float number = chance(int3(int(it.at.x), int(floor(it.at.y / 3.0)), 11));
            float4 hair = noise(float3(p.x / 0.0005, p.y / 0.0016, 4.0));
            float seen = fine * (1.0 - smoothstep(0.0002, 0.0007, pixel));
            surface.color *= 1.0 + melange * 2.0 * (number - 0.5) * fine + 0.16 * (hair.x - 0.5) * seen;
        }
        if (nap > 0 && broad > 0)
        {
            // Flecks of fibre catch the rim light along a wale. Use the cut
            // pattern for the direction, but measure the grain on the wool
            // itself so it does not pinch where the crown is gathered.
            float detail = 1.0 - smoothstep(0.00038, 0.0025, pixel);
            float4 tuft = noise(spot.rest / 0.0028);
            float4 fibre = noise(spot.rest / 0.00121);
            float amount = nap * detail;
            float2 course = p / size;
            float raised = 0.5 + 0.5 * sin(course.x * (PI / 2.0) + 0.27 * (tuft.x - 0.5));
            float ribbing = rib > 0 ? 1.0 - raised : 0.0;
            surface.color *= 1.0 - nap * 0.42 * ribbing * broad;
            surface.color *= 1.0 + amount * (0.63 * (tuft.x - 0.5) + 0.93 * (fibre.x - 0.5));
            surface.occlusion *= 1.0 - nap * 0.27 * ribbing * broad;
            surface.fuzz *= 1.0 + amount * (tuft.x - 0.5);
            surface.normal = lean(spot, surface.normal, amount * (0.19 * tuft.yzw + 0.33 * fibre.yzw));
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

    // One stitch is two legs that lean towards each other, and each sits in the one below. `q` counts stitches. How high, 0 to 1.
    static float knit(float2 q)
    {
        float across = abs(frac(q.x) - 0.5), leg = (across - 0.25) * 4.0;
        float up = frac(q.y - across * 1.5);
        float round_ = sqrt(saturate(1.0 - leg * leg));
        // Thick in the middle, and gone under the next one at its ends.
        float end = 2.0 * up - 1.0;
        return round_ * (1.0 - 0.75 * end * end * end * end) * (0.86 + 0.14 * up);
    }

    // Purl is the back of that: small arches in rows, each over the gap of the one below.
    static float purl(float2 q)
    {
        float2 p = float2(q.x, q.y * 2.0);
        float row = floor(p.y);
        p.x += 0.5 * frac(row * 0.5) * 2.0;
        float2 f = frac(p) - 0.5;
        f.y += 0.55 * f.x * f.x;
        return sqrt(saturate(1.0 - 3.4 * f.x * f.x - 4.4 * f.y * f.y));
    }

    struct Yarn
    {
        // Metres above the ground of the knit, without its stitches.
        float high;
        // The stitch itself, 0 to 1.
        float stitch;
        // How much light gets there.
        float open;
        // Another number for each bit of yarn.
        float2 at;
    }

    // `off` is how far it is from the middle of the nearest cable.
    Yarn yarn(float2 p, float off, uint kind)
    {
        Yarn out;
        float2 size = stitch * 1e-3;
        float2 q = p / size;
        out.open = 1;
        out.at = floor(q);
        if (kind == 4)
        {
            // Two up and two down. The ribs lie close together.
            float across = frac(q.x / 4.0);
            float up = smoothstep(0.0, 0.08, across) * smoothstep(0.5, 0.42, across);
            out.high = 0.45 * size.x * up;
            out.stitch = lerp(purl(q), knit(q), up);
            out.open = lerp(0.62, 1.0, saturate(up + 1.2 * abs(across - 0.75)));
            return out;
        }
        float wide = cable_size.x, reach = abs(off) - wide * 0.5;
        // Purl beside a cable lies lower than the plain knit further out.
        float plain = saturate(reach / size.x - cable_size.z / size.x + 0.5);
        if (reach > cable_size.z + size.x)
        {
            out.high = 0.0012;
            out.stitch = knit(q);
            return out;
        }
        float turn = p.y * PI / cable_size.y, way = sin(turn), over = cos(turn);
        // Two strands that lie beside each other for a while, and then cross.
        float bent = way * (1.5 - 0.5 * way * way), lean = 1.5 * (1.0 - way * way) * over * PI / cable_size.y;
        float half = wide * 0.27, side = wide * 0.235;
        float x = off;
        out.high = 0.0012 * plain;
        out.stitch = lerp(purl(q), knit(q), plain);
        float edge = abs(x) - (abs(bent) * side + half);
        out.open = lerp(0.42, 1.0, saturate(edge / 0.0045));
        float best = -1;
        for (int k = 0; k < 2; k++)
        {
            float s = k == 0 ? 1.0 : -1.0;
            float d = x - s * bent * side, slant = s * lean * side;
            // Across the strand, which leans.
            float flat = d / sqrt(1.0 + slant * slant);
            float round_ = 1.0 - flat * flat / (half * half);
            if (round_ <= 0) continue;
            // Where they cross, one lies on the other.
            float high = 0.0030 * sqrt(round_) + 0.0021 * s * over * saturate(1.3 - abs(bent)) + 0.0012;
            if (high <= best) continue;
            best = high;
            out.high = high;
            float2 own = float2(flat / size.x + 0.5 * floor(half / size.x), (p.y + flat * slant) / size.y);
            out.stitch = knit(own);
            out.at = floor(own) + float2(31.0 * (k + 1), 0);
            // The other strand shades what lies beside or under it.
            float other = abs(x + s * bent * side) - half;
            out.open = lerp(lerp(0.72, 1.0, saturate(round_ * 2.0)), lerp(0.42, 1.0, saturate(other / 0.0045)), smoothstep(0.0, 0.5, -s * over));
        }
        return out;
    }

    // How high it is, with the stitches as far as they show.
    float height(float2 p, float off, uint kind, float fine, float broad)
    {
        Yarn it = yarn(p, off, kind);
        return it.high * broad + it.stitch * stitch.x * 0.26e-3 * fine;
    }
}
