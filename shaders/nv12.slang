// Display RGBA8 to BT.709 limited-range NV12, four by two pixels per thread.
import table;

struct Push
{
    uint *out;
    uint from;
    uint width;
    uint height;
    uint spare;
}
[[vk::push_constant]] Push push;

uint luma(float3 rgb)
{
    float y = 16.0 + 219.0 * dot(rgb, float3(0.2126, 0.7152, 0.0722));
    return uint(clamp(round(y), 16.0, 235.0));
}

uint2 chroma(float3 rgb)
{
    float u = 128.0 + 224.0 * dot(rgb, float3(-0.1145721, -0.3854279, 0.5));
    float v = 128.0 + 224.0 * dot(rgb, float3(0.5, -0.4541529, -0.0458471));
    return uint2(clamp(round(u), 16.0, 240.0), clamp(round(v), 16.0, 240.0));
}

[shader("compute")]
[numthreads(8, 8, 1)]
void nv12(uint3 id : SV_DispatchThreadID)
{
    uint stride = push.width >> 2;
    uint half_h = push.height >> 1;
    if (id.x >= stride || id.y >= half_h) return;

    uint x = id.x << 2;
    uint y = id.y << 1;

    float3 p00 = textures[push.from][uint2(x + 0, y + 0)].rgb;
    float3 p01 = textures[push.from][uint2(x + 1, y + 0)].rgb;
    float3 p02 = textures[push.from][uint2(x + 2, y + 0)].rgb;
    float3 p03 = textures[push.from][uint2(x + 3, y + 0)].rgb;

    float3 p10 = textures[push.from][uint2(x + 0, y + 1)].rgb;
    float3 p11 = textures[push.from][uint2(x + 1, y + 1)].rgb;
    float3 p12 = textures[push.from][uint2(x + 2, y + 1)].rgb;
    float3 p13 = textures[push.from][uint2(x + 3, y + 1)].rgb;

    uint y0 = luma(p00) | (luma(p01) << 8) | (luma(p02) << 16) | (luma(p03) << 24);
    uint y1 = luma(p10) | (luma(p11) << 8) | (luma(p12) << 16) | (luma(p13) << 24);
    push.out[(y + 0) * stride + id.x] = y0;
    push.out[(y + 1) * stride + id.x] = y1;

    uint2 uv0 = chroma(0.25 * (p00 + p01 + p10 + p11));
    uint2 uv1 = chroma(0.25 * (p02 + p03 + p12 + p13));
    uint uv_base = push.height * stride;
    push.out[uv_base + id.y * stride + id.x] = uv0.x | (uv0.y << 8) | (uv1.x << 16) | (uv1.y << 24);
}
