// Fishnet and lace: threads with holes, from a picture that repeats. The holes themselves come from `alpha`.
import look;
import looks.threads;

struct Net : ILook
{
    // The same picture as `alpha`, to know where the middle of a thread is.
    Tex threads;
    float2 threads_scale; // 1 1
    float3 color; // 0.006 0.0055 0.0065
    float rough; // 0.7
    float specular; // 0.3
    float fuzz; // 0.1
    float round; // 0.8

    Surface look(Spot spot)
    {
        Surface surface = Surface.of(spot);
        surface.color = color;
        surface.rough = rough;
        surface.specular = specular;
        surface.fuzz = fuzz;
        if (spot.near && threads.given())
        {
            float2 uv = spot.uv * threads_scale, dx = spot.uv_across * threads_scale, dy = spot.uv_down * threads_scale;
            const float e = 1.0 / 512.0;
            float middle = threads.sample(uv, dx, dy).r;
            float2 slope = float2(threads.sample(uv + float2(e, 0), dx, dy).r, threads.sample(uv + float2(0, e), dx, dy).r) - middle;
            surface.normal = normalize(spot.normal - (spot.tangent * slope.x + spot.bitangent * slope.y) * round);
        }
        return surface;
    }
}
