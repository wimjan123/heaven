// Shared by a consumer's vertex and fragment entries. See heaven-render/src/unlit.rs.
__exported import table;

struct UnlitPush
{
    uint64_t vertices;
    uint64_t data;
    uint4 pictures;
    float2 size;
    float4 camera[4]; // columns, in the order of glam::Mat4
}
[[vk::push_constant]] UnlitPush push;

float4 project(float3 world)
{
    return push.camera[0] * world.x + push.camera[1] * world.y + push.camera[2] * world.z + push.camera[3];
}

// A procedural triangle covering the entire target. A fragment may override depth with SV_Depth.
float4 backdrop(uint vertex)
{
    return float4(vertex == 1 ? 3 : -1, vertex == 2 ? 3 : -1, 0, 1);
}
