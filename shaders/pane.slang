// Glass that is looked through: what lies behind it darkens a little, and what stands before it shines in it.
import table;
import frame;
import look;
import corner;
import surface;
import kinds;
import light;
import trace;
import air;
import bounce;

struct Through
{
    // What the glass adds, and the share of the picture behind it that stays.
    [[vk::location(0)]] [[vk::index(0)]] float4 light : SV_Target0;
    [[vk::location(0)]] [[vk::index(1)]] float4 left : SV_Target1;
}

Through look_through(Frame *frame, uint2 seen, uint2 pixel)
{
    Thing *thing = &frame.things[seen.x >> 8];
    Hit hit = { seen.x >> 8, seen.x & 255, seen.y - 1 | DRAWN, float2(0) };
    wishes = frame.wishes_at(pixel);
    saw(wishes, thing);
    float2 uv = (float2(pixel) + 0.5 + frame.now.jitter * frame.size) / frame.size;
    float3 ray = frame.now.ray(uv);
    uint3 index = corners_of(thing, hit);
    float3 a = mul(thing.place, float4(point_of(thing, index.x), 1)), b = mul(thing.place, float4(point_of(thing, index.y), 1)), c = mul(thing.place, float4(point_of(thing, index.z), 1));
    float3 e = b - a, f = c - a, from = frame.now.eye - a;
    float3 p = cross(ray, f), q = cross(from, e);
    float whole = dot(e, p), over = abs(whole) > 1e-20 ? 1.0 / whole : 0.0;
    hit.inside = saturate(float2(dot(from, p), dot(ray, q)) * over);
    float3 old;
    Spot spot = spot_of(frame, hit, frame.now.eye, dot(f, q) * over * frame.spread, old);
    Surface surface = surface_of(frame, hit, spot);
    notes = wishes;
    wishes = nullptr;
    float far = length(spot.at - frame.now.eye);
    Dice dice = Dice.roll(pixel, frame.number, 5);
    float3 h = facet(surface.normal, spot.view, square(surface.rough), dice.pair());
    float share = 0.08 * surface.specular;
    share += (1 - share) * pow(1 - saturate(dot(h, spot.view)), 5.0);
    float distance;
    float3 out = reflect(-spot.view, h);
    // A pane that hardly mirrors sends fewer rays, and each counts for more. Only the network can make something of that.
    float chance = (frame.flags & ALL_GLASS) != 0 ? 1.0 : clamp(share * 4, 0.18, 1.0);
    float3 back = dot(out, surface.normal) > 0 && dice.next() < chance ? look_along(frame, lift(spot.at, spot.flat, out, thing.loose + far * frame.loose), out, frame.spread + surface.rough * 0.3, false, false, dice, distance) : 0;
    // The haze in front of the glass was already counted for what lies behind it.
    float clear = clear_along(frame, frame.now.eye, -spot.view, far);
    Through it;
    it.light = float4((min(back, 100.0 / frame.exposure) * share / chance + surface.glow) * clear * frame.exposure, 1);
    it.left = float4(surface.color * (1 - share), 1);
    float gone = (thing.flags >> LEAVES & 255) / 255.0;
    if (gone > 0) { it.light.rgb *= 1 - gone; it.left.rgb = lerp(it.left.rgb, 1, gone); }
    return it;
}
