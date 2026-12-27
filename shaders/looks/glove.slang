// A goatskin palm turned over each fingertip and sewn into a woven back.
// The two distances in UV1 are fitted to the actor's rest hand in glove.rs.
import look;
import looks.threads;

struct Glove : ILook
{
    float3 color; // 0.023 0.034 0.046
    float3 hide; // 0.019 0.018 0.019
    float3 thread; // 0.086 0.092 0.099

    Surface look(Spot spot)
    {
        Surface surface = Surface.of(spot);
        float2 hand = spot.uv;
        float side = spot.uv1.x;
        float tip = spot.uv1.y;
        float across = hand.y;
        float lengthwise = hand.x;
        // A turned leather finger cap and the padded yoke across the metacarpals.
        float cap = 0.019 + 0.26 * side - tip;
        float join = max(side, cap);
        float yoke = lengthwise - 0.078 + 7.3 * across * across;
        float reinforcement = min(0.010 - abs(yoke), -join - 0.003);
        float skin = smoothstep(-0.00055, 0.00055, join);
        float pad = smoothstep(-0.0006, 0.0006, reinforcement);
        float gusset = 1.0 - smoothstep(0.002, 0.0035, abs(side + 0.0035));
        float leather = max(skin, pad);
        surface.color = lerp(color * (1.0 - 0.34 * gusset), hide, leather);
        surface.rough = lerp(0.68, 0.47, leather);
        surface.specular = lerp(0.32, 0.46, leather);
        surface.fuzz = 0.13 * (1.0 - leather);
        if (!spot.near) return surface;

        float pixel = spot.pixel();
        float fine = 1.0 - smoothstep(0.00028, 0.0014, pixel);
        float detail = 1.0 - smoothstep(0.00065, 0.0032, pixel);
        float4 wear = noise(spot.rest / 0.013);
        float4 grain = noise(spot.rest / 0.00136);
        float4 wrinkle = noise(spot.rest / 0.0045 + 0.28 * wear.yzw);
        float breakline = abs(wrinkle.x - 0.51);
        float furrow = (1.0 - smoothstep(0.01, 0.133, breakline)) * leather * detail;
        float polished = (0.32 + 0.68 * smoothstep(0.32, 0.8, wear.x)) * leather;
        float3 slope = 0.079 * wear.yzw + grain.yzw * fine * lerp(0.11, 0.21, leather);
        slope -= wrinkle.yzw * (0.23 * sign(wrinkle.x - 0.51) * furrow);
        surface.color *= 0.95 + 0.16 * wear.x + (grain.x - 0.5) * 0.39 * fine;
        surface.color *= 1.0 + 0.45 * polished - 0.18 * furrow;
        surface.rough += 0.14 * (wear.x - 0.5) - 0.062 * polished + 0.15 * furrow;
        surface.coat = 0.033 * polished;
        // A subtle dobby check on the back of the hand. It stays fixed to the
        // pattern, including when a thumb crosses the body of the glove.
        float2 cell = abs(frac(hand * 270.0) - 0.5);
        float weave = smoothstep(0.34, 0.48, max(cell.x, cell.y));
        surface.color *= 1.0 + 0.12 * (weave - 0.3) * detail * (1.0 - leather);
        surface.normal = lean(spot, surface.normal, slope);

        if (detail > 0.0)
        {
            // Derivatives turn the raised piping normal with each knuckle.
            float3 a = spot.across / max(dot(spot.across, spot.across), 1e-16);
            float3 b = spot.down / max(dot(spot.down, spot.down), 1e-16);
            float3 along = a * spot.uv_across.x + b * spot.uv_down.x;
            float3 palmway = a * spot.uv1_across.x + b * spot.uv1_down.x;
            float3 toCap = 0.26 * palmway - a * spot.uv1_across.y - b * spot.uv1_down.y;
            float3 acrossway = a * spot.uv_across.y + b * spot.uv_down.y;
            float3 outward = side > cap ? palmway : toCap;
            float run = side > cap ? lengthwise + 0.43 * across : across;
            // Palm grip insert, arched over the base of the thumb.
            float grip = lengthwise - 0.061 - 0.37 * across + 6.0 * across * across;
            float panel = skin > 0.5 ? grip : abs(yoke) - 0.010;
            float3 cut = skin > 0.5 ? along + (12.0 * across - 0.37) * acrossway
                                   : sign(yoke) * (along + 14.6 * across * acrossway);
            bool insert = abs(panel) < abs(join) && abs(side) > 0.0033;
            float d = insert ? panel : join;
            float3 normal = insert ? cut : outward;
            run = insert ? across : run;
            float width = abs(d);
            float welt = 1.0 - smoothstep(0.0, 0.00165, width);
            float stitch = 1.0 - smoothstep(0.00013, 0.0005 + 0.16 * pixel, abs(d - 0.00235));
            float dash = 1.0 - smoothstep(0.28, 0.42, abs(frac(306.0 * run) - 0.5));
            float seam = stitch * dash * fine;
            surface.color *= 1.0 - 0.56 * welt * detail;
            surface.color = lerp(surface.color, thread, seam);
            surface.occlusion *= 1.0 - 0.38 * detail * welt;
            surface.rough = lerp(surface.rough, 0.7, seam);
            float seamSlope = 0.58 * sign(d) * welt * detail - 0.32 * sign(d - 0.00235) * seam;
            surface.normal = normalize(surface.normal - normal * seamSlope / max(1.0, length(normal)));
        }
        return surface;
    }
}
