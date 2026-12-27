// Sand, soil and mud, dry or wet. Its numbers say which: how much water is in it, how large its grains are and how much it holds together.
import look;
import crumbs;

struct Earth : ILook
{
    // When it is dry.
    float3 color; // 0.56 0.4 0.235
    // From 0 for dry to 1 for soaked through.
    float wet; // 0
    // Which share of that falls with the rain of the weather.
    float soaks; // 0
    // Metres across a grain, or a crumb of what sticks together.
    float grain; // 0.0006
    // From 0 for loose sand to 1 for clay that breaks into lumps.
    float clods; // 0
    // How uneven it lies where nobody was: metres down for each metre along.
    float uneven; // 0.1
    // How much the grains differ in colour.
    float mixed; // 0.3

    Surface look(Spot spot)
    {
        Surface surface = Surface.of(spot);
        float3 p = spot.at;
        float pixel = pixel_of(spot);
        float water = saturate(wet + (spot.outside == nullptr ? 0 : soaks * spot.outside.wet));
        // What was pressed is smooth, and what came up around it lies there in crumbs.
        float firm = spot.gives ? smoothstep(0.02, 0.45, spot.packed) : 0;
        float sunk = spot.gives ? smoothstep(0.001, 0.012, -spot.high) : 0;
        float fresh = spot.gives ? smoothstep(0.0006, 0.006, spot.high + 0.25 * spot.lean * grain) * (1 - firm) : 0;
        float3 normal = spot.normal;
        float shade = 1, hollow = 1, tint = 0;

        // From hand-wide swells down to the crumbs.
        float broad = seen_of(0.09, pixel);
        float4 swell = swells(p / 0.09);
        float flattened = 1 - 0.85 * max(firm, sunk * (1 - clods));
        // Never much steeper than a low sun, or whole hands of it would lie in the dark.
        float3 slope = swell.yzw * (uneven * 0.3 * broad);
        float some = seen_of(0.037, pixel);
        if (some > 0) slope += swells(p / 0.037 + 1.9).yzw * (uneven * 0.3 * some);
        normal = leant(normal, slope * (flattened / (1 + 5 * length(slope))));
        shade += swell.x * lerp(0.05, 0.12, clods) * broad;
        if (spot.near)
        {
            float4 rough = swells(p / 0.021 + 3.7);
            float seen = seen_of(0.021, pixel);
            normal = leant(normal, rough.yzw * (uneven * 0.45 * seen * flattened));
            shade += rough.x * 0.04 * seen;
            // What broke off, or what never was smooth. Wet earth tears and runs together, and dry earth lies in loose crumbs everywhere.
            float dry = clods * (1 - smoothstep(0.3, 0.7, water));
            float lumpy = lerp(0.16 * fresh, 0.16 * (1 - sunk) + 0.75 * fresh, clods) * (1 - dry);
            float size = lerp(0.007, 0.02, clods);
            if (lumpy * seen_of(size, pixel) > 0.01)
            {
                float4 crumb = broken(p / size, pixel, size);
                normal = leant(normal, crumb.yzw * (0.55 * lumpy));
                hollow *= lerp(1, 0.45 + 0.55 * smoothstep(0.1, 0.55, crumb.x), lumpy);
                shade += (crumb.x - 0.5) * 0.15 * lumpy;
            }
            if (dry > 0.01)
            {
                float2 crumb = crumbled(normal, p, 0.015, pixel, dry * saturate(0.75 + 0.6 * fresh - 0.6 * max(sunk, firm)));
                hollow *= crumb.x;
                tint += crumb.y;
            }
            seen = seen_of(grain, pixel);
            if (seen > 0)
            {
                // Single grains. Water fills the space between them.
                Lump lump = Lump.at(p / grain + 11.3);
                float loose = (1 - 0.8 * water) * lerp(1, 0.5, firm) * lerp(1, 0.3, clods);
                normal = rounded(normal, lump.way, 0.42 * loose * seen);
                hollow *= lerp(1, 0.6 + 0.4 * smoothstep(0, 0.4, lump.high), loose * seen);
                tint += (lump.own - 0.5) * mixed * 2 * seen * (1 - 0.5 * water) * lerp(1, 0.4, clods);
                // Here and there one of quartz.
                if (lump.own > 0.965) surface.specular = lerp(0.35, 1.0, seen * (1 - clods));
            }
        }

        // Water makes it darker and richer. What was pressed together holds more of it than what lies loose on top.
        float damp = saturate(water * (1 + 0.25 * firm - 0.35 * fresh * (1 - clods)));
        float3 dry = color * max(shade + tint, 0.2);
        // Below the first grains even dry sand is a little cooler and darker.
        dry *= lerp(1, float3(0.80, 0.79, 0.80), max(sunk, firm) * (1 - water) * 0.8);
        surface.color = lerp(dry, pow(dry, 1.45) * 0.42, damp);
        // On what is soaked a film of water stands, first where a foot made it smooth and pressed the water out.
        float film = smoothstep(0.55, 1.0, water) * saturate(0.35 + 0.65 * max(firm, sunk) - 0.5 * fresh + 0.25 * swell.x);
        surface.rough = lerp(lerp(0.95, 0.55, damp), 0.13, film);
        surface.specular = max(surface.specular * lerp(0.6, 1.0, damp), 0.5 * film);
        surface.normal = normalize(lerp(normal, spot.normal, film * 0.5));
        surface.occlusion = lerp(hollow, 1, film * 0.7);
        surface.color *= lerp(1, hollow, 0.45);
        return surface;
    }
}
