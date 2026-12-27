// Waves and foam behind something that moves through water. heaven-render/src/ripples.rs holds the matching struct.

struct Ripples
{
    // The first square in metres of the world, how large each is, how many there are along a side, and the height of that water.
    float2 first;
    float cell;
    uint many;
    float water;
    float spare;
    // How high the water stands in each, and how much foam is on it.
    float2 *cells;

    // The slope of the water at a point, and the foam there.
    float3 read(float3 at)
    {
        // Written so that what is no number stays out as well.
        if (!(abs(at.z - water) < 0.3)) return 0;
        float2 there = (at.xy - first) / cell;
        if (!(all(there >= 1) && all(there <= float(many) - 4))) return 0;
        int2 low = int2(floor(there));
        float2 t = there - low;
        // A smooth curve through four squares each way, or one would see them in every mirror image.
        float4 x = weights(t.x), y = weights(t.y), dx = slopes(t.x), dy = slopes(t.y);
        float3 sum = 0;
        for (int j = 0; j < 4; j++)
        {
            // Counted before it is looked up. One less than an address is far beyond it for the compiler.
            uint row = uint(low.y + j - 1) * many + uint(low.x - 1);
            for (int i = 0; i < 4; i++)
            {
                float2 own = cells[row + i];
                sum += float3(own.x * dx[i] * y[j], own.x * x[i] * dy[j], own.y * x[i] * y[j]);
            }
        }
        return float3(sum.xy / cell, saturate(sum.z));
    }

    static float4 weights(float t)
    {
        float s = 1 - t;
        return float4(s * s * s, 4 - 6 * t * t + 3 * t * t * t, 4 - 6 * s * s + 3 * s * s * s, t * t * t) / 6;
    }

    static float4 slopes(float t)
    {
        float s = 1 - t;
        return float4(-s * s, t * (3 * t - 4), s * (4 - 3 * s), t * t) / 2;
    }
}
