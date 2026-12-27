// Time and weather for a dynamic sky. With a static sky, `frame.outside` is null.
// Match the layout in heaven-render/src/outside.rs.
import table;

struct Outside
{
    // Towards the sun or the moon, whichever shines on the clouds, and how strongly it does.
    float3 toward;
    // Blend weight of the dynamic sky over the static dome.
    float share;
    float3 light;
    // How closed the clouds are.
    float cover;
    // What the open sky looks like overhead and low down.
    float3 zenith;
    float stars;
    float3 horizon;
    // All of the above in the units of this place.
    float scale;
    // Towards the moon, and what its face shines.
    float3 moon_way;
    float moon;
    // How far the clouds went, in metres.
    float2 blown;
    // Rain and ground wetness. Values above one produce standing water.
    float rain;
    float wet;
    float pools;
    // Which share of the lamps and of the windows burns.
    float lamps;
    float windows;
    // How many answers the memory of light keeps.
    float patience;
    // The two last pictures of the sky, the one that is being made, and how far it is from the first to the second.
    uint sky_old, sky_new, sky_out;
    float turn;
    uint billows;
    // Which part of the picture is made now, out of how many. The first number begins at the top.
    uint slice, slices;
    uint2 size;
    // How much of its light the sky shows to whoever looks at it.
    float filter;
    // How much sky the eye sees around it goes here.
    uint *open;
    // How much paler dark stone is than it was painted: 0 in the night and for whoever stands in a room.
    float pale;
    float spare;
}

// Stone, iron and wood of the city were mixed for the night, wet and nearly black: 4% of the light, where dry stone gives back 20%.
// By day that swallows everything under a roof. So the light of the day that comes from around finds them as pale as they would be. Lamps
// and the sun itself fall on them as they were painted, and what is light already stays as it is.
float paler(Outside *it, float3 color) { return it == nullptr ? 1 : 1 + it.pale * 2.6 * exp(-9.0 * luminance(color)); }

// The dome in a flat picture: around from left to right, and up from the horizon with most of its room low down.
float2 dome_at(float3 to_unit) { return float2(0.5 + atan2(to_unit.x, to_unit.y) / (2 * PI), sqrt(acos(clamp(1 - saturate(to_unit.z), 0.0, 1.0)) / (0.5 * PI))); }

float3 dome_way(float2 uv)
{
    float z = 1 - cos(uv.y * uv.y * 0.5 * PI), a = (uv.x - 0.5) * 2 * PI, r = sqrt(max(1 - z * z, 0.0));
    return float3(sin(a) * r, cos(a) * r, z);
}

// The light of clouds, with what is seen of the open sky between them. Its last number is how open it is there.
float4 dome(Outside *it, float3 to_unit)
{
    float2 uv = dome_at(to_unit);
    // The left edge goes on at the right one, and the top does not go on below.
    uv.y = clamp(uv.y, 0.5 / it.size.y, 1 - 0.5 / it.size.y);
    float4 a = textures[it.sky_old].SampleLevel(samplers[WRAP], uv, 0), b = textures[it.sky_new].SampleLevel(samplers[WRAP], uv, 0);
    return lerp(a, b, it.turn);
}

float3 star_field(float3 to_unit, float width, float seconds)
{
    // Cells on the sides of a cube around the eye, each with a star or without.
    float3 size = abs(to_unit);
    uint side = size.x > size.y && size.x > size.z ? 0 : size.y > size.z ? 1 : 2;
    float2 flat = side == 0 ? to_unit.yz / size.x : side == 1 ? to_unit.xz / size.y : to_unit.xy / size.z;
    bool back = to_unit[side] < 0;
    static const float MANY = 70;
    float2 at = flat * MANY, cell = floor(at);
    float3 sum = 0;
    float wide = max(width, 0.0007) * MANY;
    for (int y = -1; y <= 1; y++) for (int x = -1; x <= 1; x++)
    {
        float2 other = cell + float2(x, y);
        Dice dice = Dice.roll(uint2(int2(other) + 4096), side * 2 + (back ? 1 : 0), 51);
        if (dice.next() > 0.5) continue;
        float2 off = other + dice.pair() - at;
        float bright = pow(dice.next(), 7.0), warm = dice.next(), beat = dice.next();
        float shine = exp(-dot(off, off) / (wide * wide) * 1.4) * (0.03 + bright);
        sum += lerp(float3(0.7, 0.82, 1.0), float3(1.0, 0.8, 0.62), warm * warm) * (shine * (0.8 + 0.2 * sin(seconds * (2 + 5 * beat) + beat * 60)));
    }
    return sum;
}

// The sky of this hour and weather. `width` is how much of it is asked for, in radians.
float3 sky_now(Outside *it, float3 to_unit, float width, float seconds)
{
    float4 clouds = dome(it, to_unit);
    float3 sum = clouds.rgb;
    if (width < 0.02) sum *= it.filter;
    if (width < 0.02 && clouds.a > 0.01 && to_unit.z > 0)
    {
        float low = smoothstep(0.02, 0.3, to_unit.z);
        if (it.stars > 0) sum += star_field(to_unit, width, seconds) * (it.stars * clouds.a * low);
        if (it.moon > 0)
        {
            // Larger than it is, as everybody remembers it.
            static const float RADIUS = 0.017;
            float3 one, two;
            across(it.moon_way, one, two);
            float2 at = float2(dot(to_unit, one), dot(to_unit, two)) / RADIUS;
            float d = length(at);
            if (d < 1.2 && dot(to_unit, it.moon_way) > 0)
            {
                float seas = volumes[it.billows].SampleLevel(samplers[WRAP], float3(at * 0.11 + 0.37, 0.21), 0).r;
                float edge = saturate((1 - d) / max(width / RADIUS, 0.02) + 0.5);
                sum += float3(0.92, 0.95, 1.0) * (it.moon * clouds.a * edge * lerp(0.5, 1.0, smoothstep(0.42, 0.6, seas)) * sqrt(saturate(1.05 - d * d * 0.7)));
            }
        }
    }
    return sum * it.scale;
}
