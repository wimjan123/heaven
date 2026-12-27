// How a surface answers light.
import table;
import look;

float3 f0_of(Surface it) { return lerp(0.08 * it.specular, it.color, it.metal); }
float3 diffuse_of(Surface it) { return it.color * (1.0 - it.metal); }

float3 fresnel(float3 f0, float cosine)
{
    // Below two percent nothing real reflects, so a dark f0 means that light is kept out of there.
    float edge = saturate(50.0 * f0.g);
    return f0 + (edge - f0) * pow(saturate(1.0 - cosine), 5.0);
}

float ggx(float a2, float nh) { return a2 / (PI * square(nh * nh * (a2 - 1.0) + 1.0)); }

float smith(float a2, float nv, float nl)
{
    float v = nl * sqrt(nv * nv * (1.0 - a2) + a2), l = nv * sqrt(nl * nl * (1.0 - a2) + a2);
    return 0.5 / max(v + l, 1e-6);
}

// The part of the light that a rough mirror gives back altogether (Karis, 2014).
float3 mirror_share(float3 f0, float rough, float nv)
{
    float4 r = rough * float4(-1, -0.0275, -0.572, 0.022) + float4(1, 0.0425, 1.04, -0.04);
    float a = min(r.x * r.x, exp2(-9.28 * nv)) * r.x + r.y;
    float2 ab = float2(-1.04, 1.04) * a + r.zw;
    return f0 * ab.x + saturate(50.0 * f0.g) * ab.y;
}

struct Answer
{
    float3 matte;
    float3 mirror;
}

// How much light from `l` goes to `v`, the cosine included.
Answer answer(Surface it, float3 v, float3 l, float widen = 0)
{
    Answer out = { float3(0), float3(0) };
    if (it.model == STRAND) return strand(it, v, l);
    float nl = dot(it.normal, l), nv = max(dot(it.normal, v), 1e-3);
    if (nl <= 0)
    {
        out.matte = diffuse_of(it) * (it.through * -nl / PI);
        return out;
    }
    float3 h = normalize(l + v);
    float nh = saturate(dot(it.normal, h)), vh = saturate(dot(v, h));
    float3 f0 = f0_of(it);
    float3 f = fresnel(f0, vh);
    if (it.model == SKIN)
    {
        // Oil and moisture: a sharp and a soft lobe on top of each other.
        float sharp = square(square(it.rough * 0.75)), soft = square(square(min(it.rough * 1.3, 1.0)));
        out.mirror = f * lerp(ggx(soft, nh) * smith(soft, nv, nl), ggx(sharp, nh) * smith(sharp, nv, nl), 0.35) * nl;
    }
    else
    {
        float a = saturate(square(it.rough) + widen);
        float a2 = max(a * a, 1e-6);
        out.mirror = f * (ggx(a2, nh) * smith(a2, nv, nl) * nl);
    }
    out.matte = diffuse_of(it) / PI * nl * (1.0 - mirror_share(f0, it.rough, nv));
    if (it.model == EYE)
    {
        // Light is bent at the cornea before it lands on the iris. `fuzz` says how much of this spot is iris.
        float3 within = -refract(-l, it.normal, 1.0 / 1.376);
        // The white is no hard surface, so its shadow side starts gently.
        float white = saturate((dot(it.along, l) + 0.25) / 1.25);
        float lit = lerp(white * white * 0.98, saturate(dot(it.along, within)), it.fuzz);
        out.matte = it.color / PI * lit * (1.0 - f.g);
        return out;
    }
    if (it.fuzz > 0)
    {
        // Fibres that stand up catch light along the edge (Estevez and Kulla, 2017).
        float sine = sqrt(saturate(1.0 - nh * nh));
        float sheen = (2.0 + 1.0 / 0.35) * pow(sine, 1.0 / 0.35) / (2.0 * PI) / (4.0 * (nl + nv - nl * nv)) * nl;
        out.matte = out.matte * (1.0 - 0.3 * it.fuzz) + lerp(1.0, it.color, 0.6) * (it.fuzz * sheen);
    }
    if (it.coat > 0)
    {
        float a2 = square(square(0.12));
        float top = 0.04 + 0.96 * pow(1.0 - vh, 5.0);
        out.matte *= 1.0 - it.coat * top;
        // A coat lies another way than what is under it when `along` stands up from the surface: ice that glitters on snow.
        bool own = dot(it.along, it.normal) > 0.3;
        float cnl = own ? saturate(dot(it.along, l)) : nl, cnv = own ? max(dot(it.along, v), 1e-3) : nv, cnh = own ? saturate(dot(it.along, h)) : nh;
        out.mirror = out.mirror * (1.0 - it.coat * top) + it.coat * top * ggx(a2, cnh) * smith(a2, cnv, cnl) * cnl;
    }
    return out;
}

float bell(float width, float x) { return exp(-0.5 * x * x / (width * width)) / (width * 2.50662827); }

// One strand by itself: three paths of light through a fibre (Marschner and others, 2003, in the fast form of Karis, 2016).
// `blur` is how much light has spread before it gets here.
float3 fibre(Surface it, float3 v, float3 l, float blur)
{
    float sl = clamp(dot(it.along, l), -1.0, 1.0), sv = clamp(dot(it.along, v), -1.0, 1.0);
    float cd = cos(0.5 * abs(asin(sv) - asin(sl)));
    float3 lp = l - it.along * sl, vp = v - it.along * sv;
    float phi = dot(lp, vp) * rsqrt(dot(lp, lp) * dot(vp, vp) + 1e-4);
    float half_phi = sqrt(saturate(0.5 + 0.5 * phi));
    float b = max(square(it.rough), 0.02) + blur, tilt = 0.035;
    float vl = saturate(dot(v, l));
    float3 sum = 0;
    {
        // Straight off the outside, white.
        // Tighter than what goes through, as measured on real hair. This is the band of shine on black hair.
        float width = b * 0.7 * 1.41421 * half_phi;
        float shift = 2.0 * -2.0 * tilt * (cos(tilt) * half_phi * sqrt(1.0 - sv * sv) + sin(tilt) * sv);
        float f = 0.0465 + 0.9535 * pow(1.0 - sqrt(saturate(0.5 + 0.5 * vl)), 5.0);
        sum += it.specular * 2.0 * bell(max(width, 0.01), sl + sv - shift * 0.5) * (0.25 * half_phi) * f;
    }
    {
        // Through the fibre, coloured once.
        float n = 1.19 / cd + 0.36 * cd;
        float a = 1.0 / n, h = half_phi * (1.0 + a * (0.6 - 0.8 * phi));
        float f = square(1.0 - (0.0465 + 0.9535 * pow(saturate(1.0 - cd * sqrt(saturate(1.0 - h * h))), 5.0)));
        float3 tint = pow(max(it.color, 1e-4), 0.5 * sqrt(saturate(1.0 - square(h * a))) / cd);
        sum += bell(b * 0.5 + blur * 0.5, sl + sv - tilt) * exp(-3.65 * phi - 3.98) * f * tint;
    }
    {
        // In, off the far side and out again, coloured twice. This makes the coloured shine.
        float f0 = 0.0465 + 0.9535 * pow(saturate(1.0 - cd * 0.5), 5.0);
        float f = square(1.0 - f0) * f0;
        sum += bell(b * 2.0, sl + sv - 4.0 * tilt) * exp(17.0 * phi - 16.78) * f * pow(max(it.color, 1e-4), 0.8 / cd);
    }
    return sum * sqrt(saturate(1.0 - sl * sl));
}

// A strand among others. `before` strands stand between it and the light. Some light comes straight past them, and some goes
// on through one after the other, softer and with more colour each time (after Zinke and others, 2008).
// `blur` is for light that is asked with too few rays to catch a sharp shine.
Answer strand(Surface it, float3 v, float3 l, float before = 0, float blur = 0)
{
    float past = exp(-before);
    float3 on = (1.0 - past) * pow(saturate(0.9 * pow(max(it.color, 1e-4), 0.5)), before);
    Answer out;
    out.mirror = fibre(it, v, l, blur) * past;
    if (before > 0.05) out.mirror += fibre(it, v, l, blur + min(0.08 * sqrt(before), 0.35)) * on;
    // What went around between the strands and lost its direction.
    float3 out_of = normalize(v - it.along * dot(v, it.along) + 1e-4);
    float wrap = saturate((dot(out_of, l) + 1.0) / 4.0);
    // Every bounce takes on more of the colour, so this keeps the hue of the strand but not its darkness.
    float3 tint = pow(max(it.color, 1e-5), 0.85) * pow(max(luminance(it.color), 1e-5), -0.25);
    // Not all of it, because a part already went straight through a strand and was counted there.
    out.matte = tint * (0.6 * wrap / PI) * it.occlusion * (past + on);
    return out;
}

// A direction around the normal, more often where matte surfaces look.
float3 around(float3 normal, float2 dice)
{
    float3 one, two;
    across(normal, one, two);
    float r = sqrt(dice.x), phi = 2.0 * PI * dice.y;
    return normalize(one * (r * cos(phi)) + two * (r * sin(phi)) + normal * sqrt(max(1.0 - dice.x, 0.0)));
}

// The small mirror that a rough surface turns to the viewer (Dupuy and Benyoub, 2023).
float3 facet(float3 normal, float3 v, float a, float2 dice)
{
    float3 one, two;
    across(normal, one, two);
    float3 local = float3(dot(v, one), dot(v, two), dot(v, normal));
    float3 stretched = normalize(float3(local.xy * a, max(local.z, 1e-3)));
    float phi = 2.0 * PI * dice.x;
    float z = (1.0 - dice.y) * (1.0 + stretched.z) - stretched.z;
    float r = sqrt(saturate(1.0 - z * z));
    float3 h = float3(r * cos(phi), r * sin(phi), z) + stretched;
    h = normalize(float3(h.xy * a, max(h.z, 1e-6)));
    return normalize(one * h.x + two * h.y + normal * h.z);
}
