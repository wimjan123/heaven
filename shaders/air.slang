// What lies behind everything, and the haze that far things sink into.
import table;
import frame;

// The night around the place. `width` is how much of it is asked for, in radians.
float3 sky_along(Frame *frame, float3 to_unit, float width)
{
    if (frame.outside != nullptr && frame.outside.share >= 1) return sky_now(frame.outside, to_unit, width, frame.seconds);
    float3 tonight = tonight_along(frame, to_unit, width);
    return frame.outside == nullptr ? tonight : lerp(tonight, sky_now(frame.outside, to_unit, width, frame.seconds), frame.outside.share);
}

// Static sky colour and optional dome texture.
float3 tonight_along(Frame *frame, float3 to_unit, float width)
{
    if (frame.dome == NONE) return frame.sky;
    // The middle of the picture looks along Y and its right half along X.
    float2 uv = float2(0.5 + atan2(to_unit.x, to_unit.y) / (2 * PI), acos(clamp(to_unit.z, -1.0, 1.0)) / PI);
    uint2 size;
    textures[frame.dome].GetDimensions(size.x, size.y);
    return frame.sky * textures[frame.dome].SampleLevel(samplers[WRAP], uv, log2(max(width * size.x / (2 * PI), 1.0))).rgb;
}

// The share of the light that comes through the haze. It thins out with height.
float clear_along(Frame *frame, float3 from, float3 to_unit, float far)
{
    if (frame.fog_thick <= 0) return 1;
    float begin = min(frame.fog_start, far);
    float fall = frame.fog_fall, rise = to_unit.z * (far - begin) * fall;
    float here = frame.fog_thick * exp(clamp(-fall * (from.z + to_unit.z * begin - frame.fog_height), -30.0, 30.0));
    float share = abs(rise) > 1e-3 ? (1 - exp(-clamp(rise, -30.0, 30.0))) / rise : 1 - rise * 0.5;
    return max(exp(-here * share * (far - begin)), frame.fog_least);
}

float3 through_air(Frame *frame, float3 light, float3 from, float3 to_unit, float far)
{
    float clear = clear_along(frame, from, to_unit, far);
    // The sky is painted with its own haze, so only its foot sinks into that of the city.
    if (far >= 1e4)
    {
        if (frame.outside != nullptr) clear = lerp(clear, smoothstep(-0.02, 0.2, to_unit.z), frame.outside.share);
        else if (frame.dome != NONE && frame.fog_dome_horizon.y > frame.fog_dome_horizon.x)
            clear = smoothstep(frame.fog_dome_horizon.x, frame.fog_dome_horizon.y, to_unit.z);
    }
    return light * clear + frame.fog_color * (1 - clear);
}
