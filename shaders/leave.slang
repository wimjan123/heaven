// Lays things that leave the camera over what is behind them. Both were lit in full, so every pixel is a mix of two finished answers and
// nothing of a thing is there in one picture and gone in the next.
import table;
import frame;

struct Push
{
    // The frame as it was for the things that leave: its pictures are read here.
    Frame *frame;
    // The pictures of the view, to read and to write.
    uint color, normal, diffuse, specular, distance, motion, far;
    uint spare;
}
[[vk::push_constant]] Push push;

// Light is mixed as a screen shows it. A lamp is thirty times as bright as white, and mixed as light it would stay white until its last
// moment and then be gone at once.
float3 shown(float3 light) { return light / (1.0 + max(light.r, max(light.g, light.b))); }
float3 light_of(float3 shown) { return shown / max(1.0 - max(shown.r, max(shown.g, shown.b)), 1e-4); }

// The alpha of the diffuse guide says what was repainted, see repaint.slang, and a mix of two such marks would say something else. So each
// counts by its share of the pixel. Light that changed only holds for all of it when that is most of the pixel.
float mark_of(float behind, float front, float left)
{
    float2 marks = float2(behind, front), share = float2(1.0 - left, left);
    if (any(marks < 0 && share > 0.5)) return -1;
    float2 step = select(marks < 0, 1.0, select(marks > 2, 0.0, saturate(marks - 1.0))) * share;
    float2 earlier = select(marks > 2, marks - 2.0, 0.0) * share;
    float most = max(step.x, step.y), last = max(earlier.x, earlier.y);
    return most > 0 ? 1.0 + most : last > 0 ? 2.0 + max(last, 0.002) : 1.0;
}

[shader("compute")]
[numthreads(8, 8, 1)]
void leave(uint3 id : SV_DispatchThreadID)
{
    Frame *frame = push.frame;
    uint2 pixel = id.xy;
    if (any(pixel >= frame.size)) return;
    uint2 seen = numbers[frame.visible][pixel].xy;
    if (seen.y == 0) return;
    float left = 1.0 - (frame.things[seen.x >> 8].flags >> LEAVES & 255) / 255.0;
    float4 color = images[push.color][pixel];
    images[push.color][pixel] = float4(light_of(lerp(shown(color.rgb), shown(images[frame.color_out][pixel].rgb), left)), color.a);
    float4 behind = images[push.diffuse][pixel], front = images[frame.diffuse_out][pixel], diffuse = lerp(behind, front, left);
    if (frame.changed != nullptr) diffuse.a = mark_of(behind.a, front.a, left);
    images[push.diffuse][pixel] = diffuse;
    images[push.specular][pixel] = lerp(images[push.specular][pixel], images[frame.specular_out][pixel], left);
    // Where something was cannot be mixed. The network follows what fills most of the pixel.
    if (left < 0.5) return;
    images[push.normal][pixel] = images[frame.normal_out][pixel];
    images[push.distance][pixel] = images[frame.distance_out][pixel];
    images[push.motion][pixel] = images[frame.motion_out][pixel];
    images[push.far][pixel] = images[frame.far_out][pixel];
}
