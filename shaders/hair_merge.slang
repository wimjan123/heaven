// The strands that were drawn go into the picture with the triangles.
import table;
import frame;
import hair;

struct Push
{
    uint64_t *pixels;
    uint width;
}
[[vk::push_constant]] Push push;

[shader("vertex")]
float4 vertex(uint index : SV_VulkanVertexID) : SV_Position
{
    return float4(index == 1 ? 3.0 : -1.0, index == 2 ? 3.0 : -1.0, 0.5, 1);
}

struct Out
{
    uint2 what : SV_Target;
    float depth : SV_Depth;
}

[shader("fragment")]
Out fragment(float4 position : SV_Position)
{
    uint2 pixel = uint2(position.xy);
    uint64_t value = push.pixels[pixel.y * push.width + pixel.x];
    if (value == 0) discard;
    Out out;
    out.what = uint2(uint(value >> 28 & 1023) << 8, uint(value & 0xfffffff) + 1);
    out.depth = asfloat(uint(value >> 38) << 4);
    return out;
}
