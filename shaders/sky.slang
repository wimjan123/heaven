// Works out the sky of this hour and weather: a layer of clouds with gaps, lit by the sun or the moon. It makes a picture of the whole
// dome a slice at a time, so that every ray afterwards only reads it. And it counts how much sky the eye sees around it.
import table;
import frame;
import look;
import corner;
import trace;
import outside;

struct Push { Frame *frame; }
[[vk::push_constant]] Push push;

// Metres above the city where the clouds begin and end, and the width of the pattern that they are made of.
static const float LOW = 850, HIGH = 2300, WIDE = 7000;

float many_clouds(Outside *it, float3 at)
{
    float up = saturate((at.z - LOW) / (HIGH - LOW));
    float3 there = float3((at.xy - it.blown * 18) / WIDE, at.z / (WIDE * 0.9));
    float wide = volumes[it.billows].SampleLevel(samplers[WRAP], there * 0.5 + 0.13, 0).r;
    float some = volumes[it.billows].SampleLevel(samplers[WRAP], there * 1.63 + float3(0.31, 0.7, 0.2), 0).r;
    float4 fine = volumes[it.billows].SampleLevel(samplers[WRAP], there * 5.3, 0);
    float finest = volumes[it.billows].SampleLevel(samplers[WRAP], there * 15.1 + (fine.yzw - 0.5) * 0.3, 0).r;
    float sum = wide * 0.4 + some * 0.31 + fine.r * 0.19 + finest * 0.1;
    // Flat below and heaped up above.
    float shape = smoothstep(0.0, 0.12, up) * smoothstep(1.0, 0.45, up);
    float least = lerp(0.62, 0.36, it.cover);
    return saturate((sum - least) * lerp(7.0, 4.2, it.cover)) * shape;
}

float round_light(float g, float cosine) { return (1 - g * g) / (4 * PI * pow(max(1 + g * g - 2 * g * cosine, 1e-4), 1.5)); }

[shader("compute")]
[numthreads(8, 8, 1)]
void paint(uint3 id : SV_DispatchThreadID)
{
    Outside *it = push.frame.outside;
    uint2 pixel = uint2(id.x, id.y + it.slice * (it.size.y / it.slices));
    if (any(pixel >= it.size)) return;
    float3 way = dome_way((float2(pixel) + 0.5) / it.size);
    float cosine = dot(way, it.toward);
    // The open sky: darker overhead, and brighter around whatever shines.
    float3 open = lerp(it.horizon, it.zenith, pow(saturate(way.z), 0.45));
    open += it.light * (0.035 * round_light(0.75, cosine) + 0.012 * round_light(0.2, cosine));

    // The layer bends down to the horizon, so it never gets endlessly far.
    float rise = way.z + 0.045;
    float from = LOW / rise, to = HIGH / rise;
    static const int STEPS = 20, TOWARD = 5;
    float step = (to - from) / STEPS, left = 1;
    float3 sum = 0;
    // Light from a low sun runs along the layer.
    float3 toward = normalize(float3(it.toward.xy, max(it.toward.z, 0.10)));
    float phase = 0.7 * round_light(0.62, cosine) + 0.3 * round_light(-0.15, cosine);
    for (int i = 0; i < STEPS; i++)
    {
        float t = from + step * (i + 0.5);
        float3 at = float3(way.xy * t, LOW + (HIGH - LOW) * (i + 0.5) / STEPS);
        float many = many_clouds(it, at);
        if (many <= 0.002) continue;
        float thick = many * 0.0042;
        float deep = 0;
        for (int n = 0; n < TOWARD; n++) deep += many_clouds(it, at + toward * (110.0 * (n + 0.5) * (1 + n))) * 110.0 * (1 + n) * 0.0042;
        float up = float(i + 0.5) / STEPS;
        // What hangs above keeps the open sky away, and that makes the dark bellies.
        float above = 0;
        for (int n = 0; n < 3; n++) above += many_clouds(it, at + float3(0, 0, 170.0 + 330.0 * n));
        float under = exp(-above * 0.85);
        // Straight, and after it went around inside for a while.
        float3 lit = it.light * (phase * exp(-deep * 0.9) * 0.9 + 0.05 * exp(-deep * 0.16));
        // Seen from below, clouds are lit by the city and the ground at their foot and by the open sky at their top.
        lit += it.zenith * (1.9 * under) + it.horizon * (0.34 * (1 - up) * (0.4 + 0.6 * under));
        float lost = exp(-thick * min(step, 260.0) * 2.2);
        sum += lit * (left * (1 - lost));
        left *= lost;
        if (left < 0.01) break;
    }
    // Far clouds sink into the air before them.
    float near = smoothstep(0.0, 0.2, way.z);
    float3 all = sum + open * left;
    float3 veil = it.horizon + it.light * 0.03 * round_light(0.6, cosine);
    images[it.sky_out][pixel] = float4(lerp(veil, all, near), left * near);
}

// Rays out of the eye, evenly over the upper half and a little below it. Those that meet nothing see the sky.
[shader("compute")]
[numthreads(64, 1, 1)]
void around(uint3 id : SV_DispatchThreadID)
{
    Frame *frame = push.frame;
    Outside *it = frame.outside;
    static const float ALL = 64;
    float z = 1 - (id.x + 0.5) / ALL * 1.05, a = id.x * 2.399963, r = sqrt(saturate(1 - z * z));
    Dice dice = { id.x };
    if (it.open != nullptr && !blocked(frame, frame.now.eye, float3(r * cos(a), r * sin(a), z), 80.0, SEEN | SHADOWS, dice)) InterlockedAdd(it.open[0], uint(256 * (0.25 + 0.75 * saturate(z))));
}
