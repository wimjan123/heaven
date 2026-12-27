// First only which triangle is in front, for every pixel. Looks come later, once for each pixel instead of once for each layer.
import table;
import frame;
import look;
import corner;
import holes;

struct Push
{
    Frame *frame;
    uint thing;
    uint part;
}
[[vk::push_constant]] Push push;

struct Between
{
    float4 position : SV_Position;
    float2 uv;
    nointerpolation uint thing : THING;
#ifdef WITH_HOLES
    float3 at : PLACE;
#endif
}

[shader("vertex")]
Between vertex(uint index : SV_VulkanVertexID, uint among : SV_VulkanInstanceID)
{
    // Many things of one shape stand behind each other in the list.
    uint which = push.thing + among;
    Thing *thing = &push.frame.things[which];
    Between out;
    out.thing = which;
    out.position = push.frame.now.clip(mul(thing.place, float4(thing.points[index], 1)));
    out.uv = thing.uv[index];
#ifdef WITH_HOLES
    out.at = mul(thing.place, float4(thing.points[index], 1));
#endif
#ifdef WITH_VEILS
    // Skin that comes a hair through the cloth on it still lies under it. What is no skin settles that by itself, in gather.slang.
    out.position.z *= out.position.w / max(out.position.w - 0.009, push.frame.now.near);
#endif
    return out;
}

[shader("fragment")]
uint2 fragment(Between in, uint triangle : SV_PrimitiveID) : SV_Target
{
#ifdef WITH_HOLES
    Material *material = (Material *)(push.frame.materials + uint64_t(push.frame.things[in.thing].parts[push.part].material) * MATERIAL_BYTES);
    if (hole(material, in.uv, uint2(in.position.xy), push.frame.number, in.thing * 64 + push.part)) discard;
    if (sunk(push.frame, { in.thing, push.part, triangle | DRAWN, float2(0) }, in.at)) discard;
#endif
#if defined(WITH_HOLES) || defined(WITH_VEILS)
    // Tights go with the legs in them.
    if (gone(push.frame.things[in.thing].flags, uint2(in.position.xy), push.frame.number)) discard;
#endif
    return uint2(in.thing << 8 | push.part, triangle + 1);
}
