// The skin of a MetaHuman, from the maps that were baked for it, with pores, wrinkles that come and go, ink and stockings.
import look;

float3 to_screen(float3 x) { return select(x <= 0.0031308, x * 12.92, 1.055 * pow(max(x, 0.0031308), 1.0 / 2.4) - 0.055); }
float3 from_screen(float3 x) { return select(x <= 0.04045, x / 12.92, pow((max(x, 0.04045) + 0.055) / 1.055, 2.4)); }

struct Skin : ILook
{
    Tex color_map;
    Tex normal_map;
    // Specular, roughness, metal and fuzz.
    Tex masks;
    // How far light travels in each spot.
    Tex scatter_map;
    // Pores.
    Tex micro_normal;
    Tex micro_cavity;
    // Three maps of folds and three of blood that is pressed away, as differences from the face at rest.
    Tex fold_normal_1;
    Tex fold_normal_2;
    Tex fold_normal_3;
    Tex fold_color_1;
    Tex fold_color_2;
    Tex fold_color_3;
    // Which movement counts where, four in each picture. The last one is for the lips, in the first and in the third map.
    Tex fold_mask_1a;
    Tex fold_mask_1b;
    Tex fold_mask_1c;
    Tex fold_mask_1d;
    Tex fold_mask_2a;
    Tex fold_mask_2b;
    Tex fold_mask_2c;
    Tex fold_mask_3a;
    Tex fold_mask_3b;
    Tex fold_mask_lips;
    // Tattoos in red and stockings in green.
    Tex ink;
    float micro_scale; // 44
    float micro_depth; // 0.5
    float micro_specular; // 0.5
    float specular_scale; // 0.9
    float rough_scale; // 0.95
    // Millimetres that red light travels where the map is white.
    float scatter; // 1.6
    // Down on the cheek, against the light.
    float fuzz; // 0.03
    // How rough and how shiny lipstick leaves the lips, against what was baked.
    float balm; // 0.8
    float balm_shine; // 1.2
    // How much stronger folds are than they were measured.
    float fold_depth; // 1
    float3 ink_color; // 0.15 0.15 0.15
    float ink_strength; // 1
    float ink_curve; // 1
    float3 knit_color; // 0.006 0.0055 0.0065
    float knit_strength; // 0.95
    // A body without a colour of its own has a grey picture, and these say what grey means: its tone, and how much that varies.
    float3 tone; // 0 0 0
    float3 tone_varies; // 0 0 0

    Surface look(Spot spot)
    {
        Surface surface = Surface.of(spot);
        surface.model = SKIN;
        surface.color = color_map.given() ? spot.read(color_map).rgb : float3(0.6, 0.42, 0.35);
        if (any(tone > 0.0)) surface.color = saturate((tone + (surface.color - 0.5) * 6.0 * tone_varies) / 255.0);
        // A bounced ray only wants to know about the colour.
        if (!spot.near) return surface;
        float4 read = masks.given() ? spot.read(masks) : float4(0.5, 0.45, 0, 0);
        surface.specular = read.r * specular_scale;
        surface.rough = read.g * rough_scale;
        surface.fuzz = read.a * fuzz;
        // Lips have no down, and lie at the same place in the picture of every MetaHuman. Lipstick keeps them smoother than skin.
        float2 off = (spot.uv - float2(0.5, 0.585)) / float2(0.105, 0.052);
        float painted = masks.given() ? (1.0 - smoothstep(0.02, 0.12, read.a)) * (1.0 - smoothstep(0.85, 1.0, dot(off, off))) : 0.0;
        surface.rough *= lerp(1.0, balm, painted);
        surface.specular *= lerp(1.0, balm_shine, painted);
        // Some lipstick is metal, and no light travels below that.
        surface.metal = read.b;
        surface.scatter = scatter * (1.0 - read.b) * (scatter_map.given() ? luminance(spot.read(scatter_map).rgb) : 0.6);
        float3 inside = float3(normal_map.given() ? spot.read(normal_map).xy * 2.0 - 1.0 : 0, 0);
        inside.z = sqrt(saturate(1.0 - dot(inside.xy, inside.xy)));

        if (spot.wrinkles != nullptr)
        {
            float lips_1 = fold(spot, fold_mask_lips, 4), lips_3 = fold(spot, fold_mask_lips, 10);
            float one = saturate(fold(spot, fold_mask_1a, 0) + fold(spot, fold_mask_1b, 1) + fold(spot, fold_mask_1c, 2) + fold(spot, fold_mask_1d, 3) + lips_1);
            float two = saturate(fold(spot, fold_mask_2a, 5) + fold(spot, fold_mask_2b, 6) + fold(spot, fold_mask_2c, 7));
            float three = saturate(fold(spot, fold_mask_3a, 8) + fold(spot, fold_mask_3b, 9) + lips_3);
            float3 tilt = 0, blush = 0;
            if (one > 0) { tilt += (spot.read(fold_normal_1).xyz * 2.0 - 1.0) * one; blush += (spot.read(fold_color_1).rgb - 0.5) * one; }
            if (two > 0) { tilt += (spot.read(fold_normal_2).xyz * 2.0 - 1.0) * two; blush += (spot.read(fold_color_2).rgb - 0.5) * two; }
            if (three > 0) { tilt += (spot.read(fold_normal_3).xyz * 2.0 - 1.0) * three; blush += (spot.read(fold_color_3).rgb - 0.5) * three; }
            inside += tilt * (2.0 * fold_depth);
            // The maps hold half of a difference between two pictures for a screen.
            surface.color = from_screen(saturate(to_screen(surface.color) + blush * 0.5));
        }
        if (micro_normal.given())
        {
            // Pores fade out before they turn into noise, because their picture has mips.
            inside.xy += (spot.read(micro_normal, micro_scale).xy * 2.0 - 1.0) * micro_depth;
            if (micro_cavity.given()) surface.specular *= lerp(1.0, spot.read(micro_cavity, micro_scale).r, micro_specular);
        }
        surface.normal = spot.bend(inside);

        if (ink.given())
        {
            float2 drawn = spot.read(ink).rg;
            // Ink sits below the skin, so the shine stays as it is.
            surface.color *= lerp(1.0, ink_color, pow(saturate(drawn.r * ink_strength), ink_curve));
            float knit = saturate(drawn.g * knit_strength);
            if (knit > 0)
            {
                const float e = 1.0 / 4096.0;
                float2 slope = float2(ink.sample(spot.uv + float2(e, 0), spot.uv_across, spot.uv_down).g, ink.sample(spot.uv + float2(0, e), spot.uv_across, spot.uv_down).g) - drawn.g;
                surface.normal = normalize(surface.normal - (spot.tangent * slope.x + spot.bitangent * slope.y) * 0.7);
                surface.color = lerp(surface.color, knit_color, knit);
                surface.rough = lerp(surface.rough, 0.62, knit);
                surface.specular = lerp(surface.specular, 0.3, knit);
                surface.fuzz = lerp(surface.fuzz, 0.15, knit);
                surface.scatter *= 1.0 - knit;
            }
        }
        return surface;
    }

    // Four movements of one picture. Most faces rest most of the time, so ask the picture only when one of them moves.
    float fold(Spot spot, Tex mask, uint page)
    {
        float *four = spot.wrinkles + page * 4;
        float4 now = float4(four[0], four[1], four[2], four[3]);
        return any(now > 0.002) && mask.given() ? dot(spot.read(mask), saturate(now)) : 0;
    }
}
