// Artwork on cloth and leather: a screen print, a print that was washed out, embroidery, and a patch that is sewn on. The drawing
// is one layer for each ink, side by side in one picture that says how far the edge of the ink is. So it stays sharp from close by, and
// from afar the same picture is as dark as the drawing is on average.
import look;
import looks.threads;

static const uint WASHED = 1;
static const uint STITCHED = 2;
// How far the picture counts around an edge, from no ink to all of it, as a share of how wide the drawing is.
static const float RAMP = 1.0 / 256.0;

struct Art
{
    Tex drawing;
    // Layers in it.
    float inks;
    float way;
    // The drawing, from the middle of the place that it has, and its size. Metres.
    float2 at;
    float2 size;
    float3 one;
    float3 two;
    float3 three;
    // Half of a patch with its edge, nothing for no patch, and how round its corners are. Metres.
    float2 patch;
    float round;
    float3 ground;
    float3 edge;
    // How much the years took of it.
    float worn;
}

// What it does to the cloth under it.
struct Laid
{
    float3 color;
    // How much of that shows, and how much of the threads below is gone under it.
    float cover;
    float hides;
    float rough;
    float specular;
    float occlusion;
    // How steep it is, as a slope in the world.
    float3 slope;
}

// Threads next to each other that dive into the cloth at the end of each stitch: how high, with its slope across and along.
float3 stitches(float2 p, float2 way, float wide, float long, out float number)
{
    float2 at = float2(dot(p, float2(-way.y, way.x)) / wide, dot(p, way) / long);
    float row = floor(at.x);
    number = chance(int3(int(row), 7, 3));
    at.y += frac(row * 0.382) + 0.08 * number;
    float2 f = frac(at) - 0.5;
    float dive = saturate((0.5 - abs(f.y)) * long / (wide * 1.2));
    float height = sqrt(saturate(1.0 - 3.6 * f.x * f.x)) * (0.35 + 0.65 * dive * (2.0 - dive));
    float2 slope = float2(-3.0 * f.x, dive < 1.0 ? -sign(f.y) * (1.0 - dive) * 0.8 : 0.0);
    return float3(height, float2(-way.y, way.x) * slope.x + way * slope.y);
}

// How far it is to the border between two plates of dry ink, in plates.
float cracks(float2 p)
{
    int2 cell = int2(floor(p));
    float2 f = p - floor(p), closest = 0;
    float best = 9, edge = 9;
    for (int k = 0; k < 9; k++)
    {
        int2 by = int2(k % 3, k / 3) - 1;
        float2 way = float2(by) + chances(int3(cell + by, 5)).xy * 0.9 + 0.05 - f;
        float far = dot(way, way);
        if (far < best) { best = far; closest = way; }
    }
    for (int k = 0; k < 9; k++)
    {
        int2 by = int2(k % 3, k / 3) - 1;
        float2 way = float2(by) + chances(int3(cell + by, 5)).xy * 0.9 + 0.05 - f, between = way - closest;
        if (dot(between, between) > 1e-5) edge = min(edge, dot(0.5 * (way + closest), normalize(between)));
    }
    return edge;
}

Laid lay(Spot spot, Art art)
{
    Laid out;
    out.color = 0;
    out.cover = out.hides = 0;
    out.rough = 0.6;
    out.specular = 0.3;
    out.occlusion = 1;
    out.slope = 0;
    // Which way the artwork runs in the world.
    float3 a = spot.across / max(dot(spot.across, spot.across), 1e-16), b = spot.down / max(dot(spot.down, spot.down), 1e-16);
    float3 right = a * spot.art_across.x + b * spot.art_down.x, up = a * spot.art_across.y + b * spot.art_down.y;
    // From the inside there is only cloth.
    if (dot(cross(right, up), spot.normal) <= 0) return out;
    float2 p = spot.art;
    float wide = max(length(spot.art_across), length(spot.art_down)), slim = min(length(spot.art_across), length(spot.art_down));
    // Between the two sides of a pixel that sees it at a slant.
    float pixel = max(sqrt(wide * slim), wide * 0.35);
    float2 rise = 0;
    float3 color = 0;
    float cover = 0, near = spot.near ? 1.0 : 0.0;

    bool sewn = any(art.patch > 0);
    float inside = 1, rim = 0;
    float2 out_of = 0;
    if (sewn)
    {
        float2 q = abs(p) - (art.patch - art.round);
        float far = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - art.round;
        float soft = max(pixel, 1e-5);
        inside = saturate(0.5 - far / soft);
        if (spot.near) out.occlusion = far > 0 ? lerp(0.45, 1.0, saturate(far / 0.0016)) : 1.0;
        if (inside <= 0) return out;
        out_of = all(q > 0) ? normalize(q) : q.x > q.y ? float2(1, 0) : float2(0, 1);
        out_of *= select(p < 0, -1.0, 1.0);
        rim = saturate(0.5 + (far + 0.0032) / soft);
        cover = 1;
        color = art.ground;
        out.rough = 0.85;
        out.specular = 0.2;
        float seen = near * (1.0 - smoothstep(0.0001, 0.0004, pixel));
        if (seen > 0)
        {
            // Twill, with its slanting ribs.
            float rib = sin((p.x + p.y) * (2.0 * PI / 0.0011));
            color *= 1.0 + 0.16 * rib * seen;
            rise += cos((p.x + p.y) * (2.0 * PI / 0.0011)) * 0.18 * seen;
        }
    }

    float2 uv = float2(p.x - art.at.x, art.at.y - p.y) / art.size + 0.5;
    if (all(uv > 0) && all(uv < 1))
    {
        float2 step = float2(1.0 / art.inks, -1.0) / art.size;
        float2 dx = spot.art_across * step, dy = spot.art_down * step;
        float ramp = art.size.x * RAMP;
        // Sharp as long as a pixel is smaller than the edge in the picture, and as soft as the picture itself beyond that.
        float sharp = max(ramp / max(pixel, 1e-6), 1.0);
        // Threads of embroidery end where they please.
        bool thread = uint(art.way) == STITCHED;
        float fine = near * (1.0 - smoothstep(0.00012, 0.00045, pixel));
        float3 inks[3] = { art.one, art.two, art.three };
        for (uint k = 0; k < uint(art.inks); k++)
        {
            float2 at = float2((uv.x + k) / art.inks, uv.y);
            float here = art.drawing.sample(at, dx, dy).r;
            float3 ink = inks[k];
            float amount;
            if (thread)
            {
                float turn = 0.5 + 1.15 * k, number = 0.5;
                float3 stitch = float3(0.75, 0, 0);
                float2 way = float2(cos(turn), sin(turn));
                if (fine > 0) stitch = lerp(stitch, stitches(p, way, 0.00042, 0.0042, number), fine);
                amount = saturate((here - 0.5 + (stitch.x - 0.75) * 0.25 * fine) * sharp + 0.5);
                ink *= (0.55 + 0.6 * stitch.x) * (1.0 + 0.16 * (number - 0.5) * fine);
                rise = lerp(rise, stitch.yz * 0.55, amount);
            }
            else
            {
                amount = saturate((here - 0.5) * sharp + 0.5);
            }
            if (near > 0 && here > 0.02 && here < 0.98)
            {
                // Ink and thread lie on the cloth, so their edge catches light.
                float e = ramp * 0.35;
                float2 side = float2(art.drawing.sample(at + float2(e * step.x, 0), dx, dy).r, art.drawing.sample(at + float2(0, e * step.y), dx, dy).r) - here;
                float deep = (thread ? 1.5 : 0.22) * (1.0 - smoothstep(0.15, 0.8, pixel / ramp));
                rise += side / 0.35 * deep;
                if (thread) out.occlusion = min(out.occlusion, lerp(1.0, 0.55 + 0.9 * abs(here - 0.35), saturate(deep)));
            }
            color = lerp(color, ink, amount);
            cover = max(cover, amount);
            if (amount > 0.5)
            {
                out.rough = thread ? 0.42 : 0.58;
                out.specular = thread ? 0.5 : 0.32;
            }
        }
        if (!thread && !sewn && cover > 0)
        {
            float3 q = float3(p, 0);
            // Where it creases the most, the years open cracks. They run along the ribs of the cloth, because it stretches the other way.
            float4 where = cloud(q / 0.045 + 3.0, pixel / 0.045);
            bool washed = uint(art.way) == WASHED;
            float old = saturate(art.worn * (washed ? 1.0 : 0.8) * smoothstep(0.62 - 0.4 * art.worn, 1.0 - 0.3 * art.worn, where.x) * 1.4);
            float seen = 1.0 - smoothstep(0.0002, 0.0009, pixel);
            float gone = old * 0.10;
            if (seen > 0 && old > 0)
            {
                // Large plates first, and where it is oldest those break again.
                float width = 0.00007 + 0.00013 * old, soft = max(pixel * 0.7, 2e-5);
                float2 bent = p + noise(q / 0.004).yz * 0.0004;
                float large = cracks(bent / float2(0.0042, 0.0066)) * 0.0042, small = cracks(bent / float2(0.0019, 0.0027) + 40.0) * 0.0019;
                float crack = max(smoothstep(width + soft, width - soft, large) * smoothstep(0.05, 0.3, old), smoothstep(width * 0.7 + soft, width * 0.7 - soft, small) * smoothstep(0.35, 0.7, old));
                // Not every plate came loose all around. A crack that is thinner than a pixel is only as dark as it is wide.
                crack *= smoothstep(0.42, 0.62, noise(q / 0.0065 + 23.0).x) * saturate(2.5 * width / max(pixel, 1e-6));
                gone = lerp(gone, crack, seen);
            }
            cover *= 1.0 - gone;
            if (washed)
            {
                float4 patch = cloud(q / 0.016 + 11.0, pixel / 0.016);
                cover *= lerp(0.86, 0.42 + 0.5 * patch.x, saturate(art.worn));
            }
            // What was printed into the cloth leaves its threads as they are, and a thick layer of ink fills them.
            out.hides = cover * (washed ? 0.25 : 0.72);
            if (washed) out.rough = 0.85;
        }
        else if (thread) out.hides = cover;
    }
    if (sewn)
    {
        if (rim > 0)
        {
            // The edge is a cord of thread, wound around the side.
            float along = abs(out_of.x) == 1.0 || abs(out_of.y) == 1.0 ? dot(p, float2(-out_of.y, out_of.x)) : atan2(out_of.y, out_of.x) * art.round;
            float3 cord = art.edge;
            float seen = near * (1.0 - smoothstep(0.0001, 0.0004, pixel));
            float2 q = abs(p) - (art.patch - art.round);
            float deep = saturate(-(length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - art.round) / 0.0032) * 2.0 - 1.0;
            float turn = along * (2.0 * PI / 0.00055);
            cord *= 1.0 - 0.3 * seen * (0.5 - 0.5 * cos(turn));
            float2 round_ = out_of * deep * 1.1 * near + float2(-out_of.y, out_of.x) * sin(turn) * 0.4 * seen;
            rise = lerp(rise, round_, rim);
            color = lerp(color, cord, rim);
            out.rough = lerp(out.rough, 0.5, rim);
        }
        cover *= inside;
        out.hides = cover;
    }
    out.color = color;
    out.cover = cover;
    out.slope = (right * rise.x + up * rise.y) * (near * cover);
    return out;
}

// How much of a spot is ink or patch, and nothing else about it. For cloth that one sees through.
float covered(float2 p, float2 across, float2 down, Art art)
{
    float pixel = max(sqrt(length(across) * length(down)), 1e-6);
    if (any(art.patch > 0))
    {
        float2 q = abs(p) - (art.patch - art.round);
        return saturate(0.5 - (length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - art.round) / pixel);
    }
    float2 uv = float2(p.x - art.at.x, art.at.y - p.y) / art.size + 0.5;
    if (any(uv <= 0) || any(uv >= 1)) return 0;
    float2 step = float2(1.0 / art.inks, -1.0) / art.size;
    float sharp = max(art.size.x * RAMP / pixel, 1.0), out = 0;
    for (uint k = 0; k < uint(art.inks); k++) out = max(out, saturate((art.drawing.sample(float2((uv.x + k) / art.inks, uv.y), across * step, down * step).r - 0.5) * sharp + 0.5));
    return out;
}
