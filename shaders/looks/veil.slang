// Cloth that one sees through: nets, lace, tulle, and the thin knit of tights. `cover` says how much of a spot it fills, over just
// as wide a piece of it as a pixel sees. So a thread that is finer than a pixel fills its share of that pixel, near and far away,
// and nothing has to be drawn half of the time. gather.slang mixes the cloth with what lies under it by that number, and a ray
// goes through as often as it says (surface.slang).
import look;
import looks.art;

// How the cloth lies at a spot. Both steps are over the picture and not over the cloth, because what one sees from the side is as
// much shorter as it is narrower.
struct Lie
{
    // On the pattern, in metres.
    float2 at;
    // How far that moves for each metre across the picture and down it.
    float2 across, down;
    // How far it is pulled out sideways, 1 around a thigh.
    float pulled;
    // The cosine between the way out of the cloth and the way to the viewer.
    float facing;
    // Metres of the cloth in one pixel, seen straight.
    float wide;
    // As `at` and both steps, on the artwork of the piece.
    float2 art, art_across, art_down;
}

static const uint SHEER = 0;
static const uint DIAMONDS = 1;
static const uint SQUARES = 2;
static const uint HEXAGONS = 3;
static const uint LACE = 4;
// A strip with points along one side.
static const uint EDGE = 5;
// The picture of lace once, in metres, for a strip out of it.
static const float2 PICTURE = float2(0.096, 0.128);

// How much of `wide` around `at` lies within `half` of a whole number.
float rows(float at, float half, float wide)
{
    half = min(half, 0.5);
    float2 ends = float2(at - wide * 0.5, at + wide * 0.5) + 0.5;
    float2 sum = floor(ends) * 2.0 * half + clamp(frac(ends) - 0.5 + half, 0.0, 2.0 * half);
    // Before two pixels hold a row it is only the share, or a wrong pattern shows. `wide` is a little less than a pixel.
    return lerp(saturate((sum.y - sum.x) / max(wide, 1e-5)), 2.0 * half, smoothstep(0.3, 0.65, wide));
}

struct Veil : ILook
{
    // The first of these are read by themselves as well, so keep `weave` and what follows in front.
    // 0 thin knit, 1 diamonds, 2 squares, 3 hexagons, 4 lace out of a picture, 5 a strip of it with points.
    float weave; // 0
    // Metres around a stocking, or nothing for cloth that was cut from a flat pattern.
    float around; // 0
    // How wide and how high a hole is with its threads, in metres. For lace the picture once.
    float2 cell; // 0.012 0.012
    // How thick a thread is, in metres.
    float thread; // 0.0008
    // How thick the knots are, against a thread.
    float knot; // 1.7
    // For thin knit.
    float denier; // 20
    // For a picture: how full of thread its fullest places are, and the ground between its flowers.
    float full; // 0.94
    float ground; // 0
    Tex pattern;
    float3 color; // 0.02 0.02 0.02
    float rough; // 0.7
    float specular; // 0.3
    float fuzz; // 0.15
    float through; // 0.2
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
        surface.color = color;
        surface.rough = rough;
        surface.specular = specular;
        surface.fuzz = fuzz;
        surface.through = through;
        if (art.given())
        {
            Art it = { art, art_inks, art_way, art_at, art_size, art_one, art_two, art_three, art_patch, art_round, art_ground, art_edge, art_worn };
            Laid laid = lay(spot, it);
            // At its edge a pixel is half ink and hardly any thread, and what shows of it there is ink.
            float share = smoothstep(0.0, 0.4, laid.cover);
            surface.color = lerp(surface.color, laid.color, share);
            if (spot.near)
            {
                surface.rough = lerp(surface.rough, laid.rough, share);
                surface.specular = lerp(surface.specular, laid.specular, share);
                surface.occlusion *= laid.occlusion;
                surface.normal = normalize(surface.normal - laid.slope);
            }
            surface.fuzz *= 1.0 - share;
        }
        return surface;
    }

    // From 0, where nothing is, to 1. Ink fills thin knit and small holes. On a wide net and on lace it only colours the threads.
    float cover(Lie lie, float blur = 0)
    {
        float threads = threaded(lie, blur);
        if (!art.given()) return threads;
        uint kind = uint(weave);
        bool small = kind == SHEER || kind != LACE && kind != EDGE && max(cell.x, cell.y) < 0.004;
        if (!small && !any(art_patch > 0)) return threads;
        Art it = { art, art_inks, art_way, art_at, art_size, art_one, art_two, art_three, art_patch, art_round, art_ground, art_edge, art_worn };
        return max(threads, 0.97 * covered(lie.art, lie.art_across * max(lie.wide, blur), lie.art_down * max(lie.wide, blur), it));
    }

    float threaded(Lie lie, float blur)
    {
        float wide = max(lie.wide, blur), facing = max(lie.facing, 0.12);
        uint kind = uint(weave);
        if (kind == SHEER)
        {
            // Nylon that is pulled out has fewer threads in a spot, and from the side a look goes through more of them.
            float thick = denier / 72.0 / (0.35 + 0.72 * lie.pulled) / facing;
            return 1.0 - exp(-thick);
        }
        float2 size = cell;
        // As many holes around the leg as fit, so that the pattern closes.
        if (around > 0) size.x = around / max(round(around / size.x), 1.0);
        if (kind == LACE)
        {
            if (!pattern.given()) return 0.5;
            float2 uv = lie.at / size;
            float there = pattern.sample(uv, lie.across / size * wide, lie.down / size * wide).r;
            return saturate(max(there, ground) * full);
        }
        if (kind == EDGE)
        {
            if (!pattern.given()) return 0.5;
            // `cell` is one point along the strip and how wide the strip is. Between two points it goes in by a third of a point.
            float turn = PI * lie.at.x / size.x, deep = size.x * 0.3, bow = sqrt(abs(sin(turn)) + 0.02);
            float slope = deep * 0.5 * abs(cos(turn)) * PI / size.x / bow;
            float within = (size.y - deep + deep * bow - lie.at.y) / sqrt(1.0 + slope * slope);
            float lace = pattern.sample(lie.at / PICTURE, lie.across / PICTURE * wide, lie.down / PICTURE * wide).r * full;
            // A cord along the points with a row of small holes behind it, and a woven band where it is sewn on.
            float cord = saturate((thread - within) / wide + 0.5);
            float side = abs(frac(lie.at.x / size.x * 8.0) - 0.5) * size.x / 8.0;
            float hole = saturate((0.0011 - length(float2(side, within - thread * 2.4))) / wide + 0.5);
            float row = saturate((thread * 3.6 - within) / wide + 0.5) * (1.0 - hole);
            float band = saturate((0.0025 - lie.at.y) / wide + 0.5);
            return max(max(lace, 0.12), max(max(cord, row * 0.85), band)) * saturate(within / wide + 0.5);
        }
        float2 p = lie.at / size, px = lie.across / size, py = lie.down / size;
        if (kind == HEXAGONS)
        {
            // The nearest of the six sides around the middle of a hole.
            const float2 s = float2(1.0, 1.7320508);
            float2 q = p * float2(1.0, s.y);
            float4 middles = floor(float4(q, q - float2(0.5, 1.0)) / s.xyxy) + 0.5;
            float2 one = q - middles.xy * s, two = q - (middles.zw + 0.5) * s;
            float2 off = abs(dot(one, one) < dot(two, two) ? one : two);
            float side = 0.5 - max(dot(off, s * 0.5), off.x);
            float step = max(length(float2(length(px), length(py))) * 0.7071, 1e-5), half = thread * 0.5 * step, soft = max(wide * step, 1e-4);
            float mean = 1.0 - square(1.0 - 2.0 * min(half, 0.5));
            return lerp(saturate((half - side) / soft + 0.5), mean, smoothstep(0.15, 0.36, soft));
        }
        // Two families of threads that cross.
        float2 a, step;
        if (kind == DIAMONDS)
        {
            a = float2(p.x + p.y, p.x - p.y);
            step = float2(length(float2(px.x + px.y, py.x + py.y)), length(float2(px.x - px.y, py.x - py.y)));
        }
        else
        {
            a = p;
            step = float2(length(float2(px.x, py.x)), length(float2(px.y, py.y)));
        }
        // Where a net bunches up, as between toes, its threads lie on each other. They never fill much more than they were made for.
        float2 half = min(thread * 0.5 * step, thread / min(size.x, size.y) * 2.6), soft = max(wide * step, 1e-4);
        float one = rows(a.x, half.x, soft.x), two = rows(a.y, half.y, soft.y);
        float out = 1.0 - (1.0 - one) * (1.0 - two);
        // The knots, as long as they are there to be seen.
        float2 off = abs(frac(a + 0.5) - 0.5) / max(half, 1e-5) * (thread * 0.5);
        float near = 1.0 - smoothstep(0.15, 0.4, max(soft.x, soft.y));
        if (near > 0) out = max(out, near * saturate((thread * 0.5 * knot - length(off) * 0.75) / wide + 0.5));
        return out;
    }

    // How much light still reaches what lies right under it, with the colour that it takes on.
    float3 under(Lie lie)
    {
        float hidden;
        if (uint(weave) == SHEER)
        {
            lie.facing = 0.62;
            hidden = cover(lie);
        }
        else hidden = cover(lie, 0.003) * 0.75;
        return lerp(1.0, sqrt(saturate(color)) * 0.8, hidden);
    }
}
