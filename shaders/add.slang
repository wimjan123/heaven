// Many noisy pictures of the same moment make one clean one.
import table;

struct Push
{
    uint from, sum, sum_out, out;
    uint2 size;
    uint count;
}
[[vk::push_constant]] Push push;

[shader("compute")]
[numthreads(8, 8, 1)]
void add(uint3 id : SV_DispatchThreadID)
{
    // The large picture gets every sample at the place where it really was, spread over the pixels it covers.
    if (any(id.xy >= push.size)) return;
    float3 sum = (push.count > 0 ? textures[push.sum][id.xy].rgb : 0) + textures[push.from][id.xy].rgb;
    images[push.sum_out][id.xy] = float4(sum, 1);
    images[push.out][id.xy] = float4(sum / float(push.count + 1), 1);
}
