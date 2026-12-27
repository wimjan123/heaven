// Cloth that one sees through and that hangs in front of something, over the finished light of what is behind it. gather.slang said
// how much of each pixel it fills, so nothing here is there in one picture and gone in the next. Its light comes out of the memory
// of bounced light, because one lamp for each pixel would be noise that nobody takes out any more.
import table;
import frame;
import look;
import corner;
import surface;
import light;
import trace;
import lamp;
import cells;
import air;
import bounce;

struct Push
{
    Frame *frame;
    // The picture that it goes over.
    uint picture;
    uint spare;
}
[[vk::push_constant]] Push push;

// The share of rays that also see what the room gives back, and how light a room is.
static const float SEE = 1.0 / 3.0, ROOM = 0.25;
static const float LEAST = 0.02;

float3 light_on(Frame *frame, Surface surface, float3 at, float3 view, uint2 pixel, inout Dice dice)
{
    float3 color = max(surface.color, LEAST);
    // The mean of a few cells around it, because nothing evens this out afterwards.
    uint slot = NONE;
    float4 known = 0;
    for (uint i = 0; i < 4; i++)
    {
        slot = find_cell(frame, cell_key(frame, at, surface.normal, dice));
        float4 one = slot != NONE ? unpack_cell_mean(frame.cell_means[slot]) : 0;
        if (one.w >= 1) known += float4(one.rgb, 1);
    }
    bool enough = known.w > 0;
    known.rgb /= max(known.w, 1.0);
    if (enough && !learns(frame, pixel)) return known.rgb * color;
    Answer it = lamp_light(frame, surface, at, surface.normal, view, true, true, dice, 0.002);
    float3 light = it.matte;
    if (dice.next() < SEE)
    {
        float3 next = around(surface.normal, dice.pair());
        Hit hit;
        float distance;
        if (closest(frame, lift(at, surface.normal, next, 0.002), next, 1e4, dice, hit, distance))
        {
            float3 unused;
            Spot there = spot_of(frame, hit, at, 0.05, unused);
            uint far = find_cell(frame, cell_key(frame, there.at, there.flat, dice));
            if (far != NONE) light += 1.0 / SEE * ROOM * unpack_cell_mean(frame.cell_means[far]).rgb * color;
        }
        else light += 1.0 / SEE * sky_along(frame, next, 0.5) * color;
    }
    teach(frame, slot, light / color);
    return enough ? known.rgb * color : light;
}

[shader("compute")]
[numthreads(8, 8, 1)]
void veils(uint3 id : SV_DispatchThreadID)
{
    Frame *frame = push.frame;
    uint2 pixel = id.xy;
    if (any(pixel >= frame.size)) return;
    uint2 hung = numbers[frame.veil][pixel].xy;
    if (hung.x == 0) return;
    float share = float(hung.x >> 24) / 255.0;
    float2 uv = (float2(pixel) + 0.5 + frame.now.jitter * frame.size) / frame.size;
    float3 ray = frame.now.ray(uv);
    float far = unpackHalf2x16ToFloat(hung.y & 0x7fff).x;
    Surface surface = {};
    surface.color = square3(float3(hung.x & 255, hung.x >> 8 & 255, hung.x >> 16 & 255) / 255.0);
    surface.normal = unfold((hung.y >> 16 & 255) * 257 | (hung.y >> 24) * 257 << 16);
    surface.rough = 0.8;
    surface.specular = 0.2;
    surface.fuzz = 0.15;
    surface.occlusion = 1;
    surface.through = 0.4;
    surface.along = float3(1, 0, 0);
    surface.model = PLAIN;
    Dice dice = Dice.roll(pixel, frame.number, 7);
    meets_thin = false;
    notes = frame.wishes_at(pixel);
    float3 way = normalize(ray), at = frame.now.eye + ray * far;
    float3 light = light_on(frame, surface, at, -way, pixel, dice);
    light = through_air(frame, light, frame.now.eye, way, length(ray) * far) * frame.exposure;
    // Pale cloth lets more of what is behind it shine through its threads.
    float4 behind = images[push.picture][pixel];
    images[push.picture][pixel] = float4(behind.rgb * (1.0 - share * (1.0 - 0.3 * surface.color)) + min(light, 100.0) * share, behind.a);
}
