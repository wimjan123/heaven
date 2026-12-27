// Water on the ground: where it stands, and what falling drops do to it.
__exported import look;

struct Wetness
{
    // Damp, dirt and verdigris, between 0.2 and 0.8.
    float3 mask;

    static Wetness of(Spot spot, Tex whole, float4 whole_at, Tex near, float4 near_at)
    {
        float3 far = read(spot, whole, whole_at);
        float2 there = (spot.at.xy - near_at.xy) / near_at.zw;
        float edge = min(min(there.x, there.y), min(1 - there.x, 1 - there.y));
        if (edge > 0 && near.given()) far = lerp(far, read(spot, near, near_at), saturate(edge * 12));
        return { far * 0.6 + 0.2 };
    }

    static float3 read(Spot spot, Tex map, float4 at)
    {
        float2 flip = float2(1, -1) / at.zw;
        float2 there = (spot.at.xy - at.xy) / at.zw;
        return map.sample(saturate(float2(there.x, 1 - there.y)), spot.across.xy * flip, spot.down.xy * flip).rgb;
    }
}

// The slope that rings of falling drops give to water. `many` is how many drops a square metre gets each second. Rings that
// are finer than a pixel of `width` metres melt away.
float2 rings(float2 at, float seconds, float many, float width)
{
    static const float LIFE = 0.55, REACH = 0.075, WAVE = 0.016;
    float fade = saturate(1.4 - width / (WAVE * 0.5));
    if (fade <= 0) return 0;
    // Every cell gets one drop a round, and there are enough cells and layers to get to `many`.
    static const float CELL = 0.16;
    int layers = clamp(int(ceil(many * CELL * CELL * LIFE)), 1, 4);
    float chance = saturate(many * CELL * CELL * LIFE / layers);
    float2 lean = 0;
    for (int layer = 0; layer < layers; layer++)
    {
        float2 place = at / CELL + layer * 17.3;
        for (int i = -1; i <= 1; i++) for (int j = -1; j <= 1; j++)
        {
            float2 cell = floor(place) + float2(i, j);
            Dice dice = Dice.roll(uint2(int2(cell) + 65536), 0, layer);
            float age = seconds / LIFE + dice.next() * 31;
            dice = Dice.roll(uint2(int2(cell) + 65536), uint(floor(age)), layer + 9);
            if (dice.next() > chance) continue;
            float2 off = (place - cell - 0.15 - 0.7 * dice.pair()) * CELL;
            float t = frac(age), d = max(length(off), 1e-4);
            float ring = d - t * REACH;
            // A crest that runs out, with a smaller one behind it.
            lean += off / d * (exp(-square(ring / (WAVE * 0.6))) * sin(ring * (2 * PI / WAVE)) * square(1 - t) * smoothstep(0, 0.06, t));
        }
    }
    return lean * (0.5 * fade);
}

// A stone or a floor that was drawn wet, in the weather that it is now. `soaks` is how much of that was water.
Surface weathered(Surface surface, Spot spot, float soaks)
{
    float dry = soaks * (1 - spot.outside.wet);
    // Water makes stone darker and smooth.
    surface.rough = lerp(surface.rough, 0.62 + 0.36 * surface.rough, dry);
    surface.color = lerp(surface.color, min(surface.color * 1.7, 0.9), dry);
    surface.specular *= 1 - 0.45 * dry;
    float more = soaks * saturate(spot.outside.pools - 1);
    if (more > 0 && spot.flat.z > 0.9)
    {
        // It stands where the street lies a little lower.
        float2 at = spot.at.xy;
        float low = sin(at.x * 0.83 + 1.7 * sin(at.y * 0.61)) * sin(at.y * 0.97 + 1.3 * sin(at.x * 0.47 + 2)) * 0.5 + 0.5;
        low = low * 0.75 + 0.25 * (sin(at.x * 3.1 + at.y * 1.3) * sin(at.y * 2.7 - at.x * 1.9) * 0.5 + 0.5);
        float film = smoothstep(1 - 0.62 * more, 1.12 - 0.62 * more, low);
        surface.rough = lerp(surface.rough, 0.05, film);
        surface.color *= 1 - 0.45 * film;
        surface.normal = normalize(lerp(surface.normal, spot.flat, film * 0.94));
        if (spot.near && film > 0.05) surface.normal = normalize(surface.normal + float3(rings(at, spot.seconds, 14 * spot.outside.rain, max(length(spot.across), length(spot.down))), 0) * film);
    }
    return surface;
}

// The part of the evening at which something with its own switch goes on, from 0 to 1. A game that switches its own lamps has to use the same formula.
float own_hour(float3 at)
{
    int3 cell = int3(round(at * 4));
    uint mixed = uint(cell.x) * 73856093u ^ uint(cell.y) * 19349663u ^ uint(cell.z) * 83492791u;
    return float((mixed * 2654435761u) >> 16) / 65535.0;
}

float burns(float share, float own) { return saturate((share * 1.1 - own) * 10); }
