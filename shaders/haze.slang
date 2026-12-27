// Light that hangs in the air. Every pixel looks at one place along its view and asks one lamp, and the resolve makes a soft
// cone out of all those dots.
import table;
import frame;
import look;
import light;
import trace;
import lamp;

// An upright column of mist.
struct Haze
{
    float3 at;
    float radius;
    float3 color;
    float height;
    // How much of the light it catches in a metre.
    float density;
    // Softness of the edge, as a share of the radius.
    float edge;
}

// More light goes on than comes back (Henyey and Greenstein, 1941).
float forward(float cosine)
{
    const float g = 0.35;
    return (1 - g * g) / (4 * PI * pow(max(1 + g * g - 2 * g * cosine, 1e-4), 1.5));
}

float thick(Haze haze, float3 at)
{
    float side = length(at.xy - haze.at.xy) / haze.radius, up = (at.z - haze.at.z) / haze.height;
    return haze.density * smoothstep(1.0, 1.0 - haze.edge, side) * smoothstep(0.0, 0.08, up) * smoothstep(1.0, 0.9, up);
}

// What the air adds, and in `left` the share of the picture behind it that is still seen.
float3 hang(Frame *frame, Haze *hazes, uint count, float3 from, float3 to_unit, float far, inout Dice dice, out float left)
{
    float3 sum = 0;
    left = 1;
    for (uint i = 0; i < count; i++)
    {
        Haze haze = hazes[i];
        // The stretch of the view inside the column.
        float2 o = from.xy - haze.at.xy, d = to_unit.xy;
        float a = max(dot(d, d), 1e-8), b = dot(o, d), c = dot(o, o) - square(haze.radius), root = b * b - a * c;
        if (root <= 0) continue;
        root = sqrt(root);
        float2 span = float2(-b - root, -b + root) / a;
        float2 heights = (float2(haze.at.z, haze.at.z + haze.height) - from.z) / (abs(to_unit.z) > 1e-6 ? to_unit.z : 1e-6);
        float begin = max(max(span.x, min(heights.x, heights.y)), 0.0), end = min(min(span.y, max(heights.x, heights.y)), far);
        if (end <= begin) continue;
        float t = lerp(begin, end, dice.next());
        float3 at = from + to_unit * t;
        float here = thick(haze, at) * (end - begin);
        float lost = exp(-here);

        float total = 0, chosen = 0;
        uint which = NONE;
        for (uint n = 0; n < frame.lamp_count; n++)
        {
            Lamp lamp = frame.lamps[n];
            if (lamp.people_only != 0) continue;
            float3 toward;
            float distance;
            float worth = luminance(shine(lamp, at, toward, distance)) * forward(dot(to_unit, toward));
            total += worth;
            if (dice.next() * total < worth) { which = n; chosen = worth; }
        }
        if (which != NONE)
        {
            Lamp lamp = frame.lamps[which];
            float3 middle;
            float distance, share;
            float3 light = shine(lamp, at, middle, distance);
            float3 toward = aim(lamp, at, dice, distance, share);
            if (lamp.shadow == 0 || !blocked(frame, at, toward, distance - max(lamp.housing, 0.002), SHADOWS, dice))
                sum += light * haze.color * (share * forward(dot(to_unit, toward)) * total / chosen * (1 - lost) * left);
        }
        left *= lost;
    }
    return sum;
}
