import unlit;

struct Point { float3 world; uint area; }
struct Corner { float4 at : SV_Position; nointerpolation uint area : AREA; }

[shader("vertex")]
Corner vertex(uint i : SV_VertexID)
{
    Point point = ((Point *)push.vertices)[i];
    Corner result;
    result.at = project(point.world);
    result.area = point.area;
    return result;
}

[shader("fragment")]
float4 fragment(Corner corner) : SV_Target
{
    return ((float4 *)push.data)[corner.area];
}
