// Prints and woven patterns that lie on the flat pattern of a garment, in metres, so they run with the cloth.
import look;

// How much of a line that is `wide` around the middle of each step shows, softened over a pixel. Far away it is as much as its share.
float line(float at, float step, float wide, float pixel)
{
    float far = abs(frac(at / step + 0.5) - 0.5) * step, soft = max(pixel * 0.7, 1e-4);
    return lerp(smoothstep(wide * 0.5 + soft, wide * 0.5 - soft, far), saturate(wide / step), smoothstep(0.25, 0.7, pixel / step));
}

// Which kind of panel this is on a piece whose pattern goes on over its seams (heaven-bake/src/wear/seams.rs): 1 the front, 2 the back,
// 3 a sleeve, 4 an edge such as a cuff, and 0 for anything else. What stays in `at` is where it is on that panel.
uint panel(inout float2 at)
{
    float kind = floor(at.x / 4.0 + 0.5);
    at.x -= kind * 4.0;
    return uint(max(kind, 0.0));
}

// 1 stripes, 2 checks, 3 dots, 4 diamonds, 5 herringbone, 6 houndstooth. How much of the second colour shows.
float printed(float2 at, uint kind, float2 size, float pixel)
{
    float fine = smoothstep(0.25, 0.7, pixel / max(size.x, 1e-4));
    if (kind == 1) return line(at.x, size.x, size.y >= size.x ? size.x * 0.5 : size.y, pixel);
    if (kind == 2)
    {
        float wide = size.y >= size.x ? size.x : size.y, step = size.y >= size.x ? size.x * 2 : size.x;
        // Where both ways cross the colour is full, and half of it elsewhere.
        return (line(at.x, step, wide, pixel) + line(at.y, step, wide, pixel)) * 0.5;
    }
    if (kind == 3)
    {
        float row = floor(at.y / size.x + 0.5);
        float2 p = float2(at.x + (uint(abs(row)) % 2) * size.x * 0.5, at.y) / size.x;
        float far = length(frac(p + 0.5) - 0.5) * size.x, soft = max(pixel * 0.7, 1e-4);
        return lerp(smoothstep(size.y * 0.5 + soft, size.y * 0.5 - soft, far), 0.785 * size.y * size.y / (size.x * size.x), fine);
    }
    if (kind == 4)
    {
        float2 p = at / size;
        float a = frac(p.x + p.y), b = frac(p.x - p.y), soft = max(pixel / size.x, 0.004);
        float one = smoothstep(0.5 - soft, 0.5 + soft, a) * smoothstep(1.0, 1.0 - soft, a), two = smoothstep(0.5 - soft, 0.5 + soft, b) * smoothstep(1.0, 1.0 - soft, b);
        return lerp(abs(one - two), 0.5, fine);
    }
    if (kind == 5)
    {
        // Slanting lines that turn around with each rib.
        float rib = floor(at.x / size.x);
        float slant = (uint(abs(rib)) % 2 == 0 ? 1.0 : -1.0) * at.x + at.y;
        return line(slant, size.y, size.y * 0.45, pixel);
    }
    // Houndstooth: two twills of four dark and four light threads.
    float2 cell = at / size.x * 8.0;
    int2 thread = int2(floor(cell)) & 7;
    bool warp = ((uint(int(floor(cell.x)) + int(floor(cell.y))) & 3) < 2);
    return lerp((warp ? thread.x < 4 : thread.y < 4) ? 1.0 : 0.0, 0.5, smoothstep(0.1, 0.5, pixel / size.x * 4.0));
}
