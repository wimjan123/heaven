// Shared surface sampling and tiling helpers.
__exported import look;

// Noise frequency in cycles per texture tile.
static const float CYCLES = 118.4;

// A map whose rows were counted from the bottom when it was made.
struct Tiled
{
    float2 uv, across, down;

    static Tiled of(Spot spot, float2 times) { return of(spot.uv, spot, times); }

    static Tiled of(float2 uv, Spot spot, float2 times)
    {
        return { float2(uv.x * times.x, uv.y * times.y + 1 - times.y), spot.uv_across * times, spot.uv_down * times };
    }

    float4 read(Tex picture) { return picture.sample(uv, across, down); }

    // Slope of a normal map with X and Y in it.
    float2 slope(Tex picture)
    {
        float2 side = read(picture).xy * 2 - 1;
        return side / max(sqrt(saturate(1 - dot(side, side))), 0.05);
    }
}

// The slope in a map that holds X and Y of a normal.
float2 slope_of(float2 read)
{
    float2 side = read * 2 - 1;
    return side / max(sqrt(saturate(1 - dot(side, side))), 0.05);
}

float ramp(float x, float low, float high) { return saturate((x - low) / (high - low)); }

// Noise is kept between 0.2 and 0.8 in its file, to use all of its eight bits.
float noise(Tex picture, Tiled at) { return at.read(picture).r * 0.6 + 0.2; }
