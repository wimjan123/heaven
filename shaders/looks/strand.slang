// Hair, brows and lashes. The colour comes from what is in a hair: black and red pigment, and dye on top.
import look;

struct StrandLook : ILook
{
    // How much pigment, from white to black, and how much of it is red.
    float melanin; // 0.5
    float redness; // 0.2
    float3 dye; // 1 1 1
    float rough; // 0.37
    // Differences between strands. Smooth hair shows the fine ones and rough hair the coarse ones.
    float melanin_fine; // 0.7
    float melanin_coarse; // 0.4
    float red_varies; // 0
    float rough_varies; // 0.35
    // The shine of the dullest and of the brightest strand.
    float shine_low; // 0.45
    float shine_high; // 0.75
    float shine; // 0.5
    // Frizz that is finer than the strands were modelled.
    float frizz; // 0.15
    // How much lighter and darker strands and whole locks are, in doublings. Also for dyed hair, where pigment has no say.
    float strand_varies; // 0.9
    float lock_varies; // 1.1
    // Coloured locks, where the mask over the roots is light.
    Tex streak_mask;
    float streaks; // 0
    float streak_melanin; // 0.3
    float streak_redness; // 0
    float3 streak_dye; // 1 1 1
    float streak_from; // 0.2
    float streak_strength; // 0.5

    Surface look(Spot spot)
    {
        Surface surface = Surface.of(spot);
        surface.model = STRAND;
        float amount = lerp(melanin_fine, melanin_coarse, saturate(rough * 2.0));
        float3 hue = dye;
        float black = vary(melanin, amount, spot.color.x), red = vary(redness, red_varies, spot.color.x);
        if (streaks > 0 && streak_mask.given())
        {
            float here = streak_mask.sample(spot.uv1, 0, 0).r * saturate((spot.uv.y - streak_from) * 4.0 + 0.5) * streaks;
            here = saturate(here * 2.0 * streak_strength + (spot.color.y - 0.5) * 0.3 * here);
            black = lerp(black, vary(streak_melanin, amount, spot.color.x), here);
            red = lerp(red, streak_redness, here);
            hue = lerp(hue, streak_dye, here);
        }
        // Strands that grow close to each other belong to one lock, a few millimetres wide.
        float lighter = strand_varies * (spot.color.y - 0.5) + lock_varies * (cloudy(spot.local * 160.0) - 0.5);
        surface.color = min(redder(pigment(black, red) * hue, red) * exp2(lighter), 0.95);
        surface.rough = vary(rough, rough_varies, spot.color.z);
        surface.specular = lerp(shine_high, shine_low, spot.color.x) * shine;
        surface.along = spot.tangent;
        if (frizz != 0)
        {
            // A strand turns a little on its way, in steps of a few millimetres that blend into each other.
            float place = spot.uv.y * 24.0 + spot.color.w * 64.0;
            float4 one = noise(floor(place) + spot.uv.x * 4096.0), two = noise(floor(place) + 1.0 + spot.uv.x * 4096.0);
            surface.along = normalize(spot.tangent + (lerp(one, two, smoothstep(0, 1, frac(place))).xyz - 0.5) * frizz);
        }
        surface.normal = normalize(spot.view - surface.along * dot(spot.view, surface.along) + 1e-4);
        return surface;
    }

    // Bends a share between 0 and 1 without ever leaving it, so that black hair stays black.
    static float vary(float value, float amount, float chance) { return pow(saturate(value), pow(1.0 + amount, 1.0 - 2.0 * chance)); }

    // Melanin absorption coefficients from Chiang et al. (2016), as used in Blender Cycles (Apache-2.0; see NOTICE).
    static float3 pigment(float melanin, float redness)
    {
        float much = -log(max(1.0 - pow(melanin, 2.2), 1e-4));
        float3 dim = much * ((1.0 - redness) * float3(0.506, 0.841, 1.653) + redness * float3(0.343, 0.733, 1.924));
        return exp(-5.888 * sqrt(dim));
    }

    // Pheomelanin absorption alone looks slightly muted on copper and red hair.
    // Gently enrich chroma and warm midtones as redness rises, leaving dark hair neutral.
    static float3 redder(float3 color, float redness)
    {
        float luma = dot(color, float3(0.2126, 0.7152, 0.0722));
        float3 chroma = color - luma;
        float3 warmed = saturate(luma + chroma * 1.18 + float3(0.06, -0.015, -0.04) * luma);
        float weight = saturate(redness * redness) * smoothstep(0.0, 0.04, luma);
        return lerp(color, warmed, weight);
    }

    static float4 noise(float at) { return frac(sin(at * float4(12.9898, 78.233, 37.719, 4.581)) * 43758.5453); }

    // Soft noise between 0 and 1, about one hill a unit.
    static float cloudy(float3 at)
    {
        float3 low = floor(at), inside = smoothstep(0, 1, at - low);
        float sum = 0;
        for (uint i = 0; i < 8; i++)
        {
            float3 side = float3(i & 1, i >> 1 & 1, i >> 2);
            float3 near = select(side == 1, inside, 1.0 - inside);
            sum += near.x * near.y * near.z * frac(sin(dot(low + side, float3(127.1, 311.7, 74.7))) * 43758.5453);
        }
        return saturate((sum - 0.5) * 1.6 + 0.5);
    }
}
