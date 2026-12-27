import unlit;

[shader("vertex")]
float4 vertex(uint i : SV_VertexID) : SV_Position { return backdrop(i); }

[shader("fragment")]
float4 fragment(float4 at : SV_Position, out float depth : SV_Depth) : SV_Target
{
    float2 uv = at.xy / push.size;
    float y = textures[push.pictures.x].SampleLevel(samplers[NEAREST], uv, 0).r;
    float2 chroma = textures[push.pictures.y].SampleLevel(samplers[NEAREST], uv, 0).rg;
    depth = numbers[push.pictures.z].Load(int3(int(uv.x * 2), 0, 0)).r / 65535.0;
    // Show each component in its own channel so that the test can check them independently.
    return float4(y, chroma, 1);
}
