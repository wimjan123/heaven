// Leaves, lashes and lace: pictures with holes in them.
import table;
import look;
import frame;
import corner;

// Somebody who goes because she is too near the eye. Everything of her loses the same pixels, so nothing shows of what is behind her front.
bool gone(uint flags, uint2 pixel, uint picture)
{
    uint much = flags >> GONE & 255;
    if (much == 0) return false;
    Dice dice = Dice.roll(pixel, picture, 7);
    return dice.next() * 255 < much;
}

// Whether a patch of ground that gives way is drawn here instead. What is drawn of the ground may lie a pixel beside what the patch was laid
// on, and then a little of both keeps the border shut. They are the same there.
bool sunk(Frame *frame, Hit hit, float3 at)
{
    Thing *thing = &frame.things[hit.thing];
    if ((thing.flags & UNDER) == 0) return false;
    float cell = frame.softs[firstbitlow(thing.beds)].cell, far = length(at - frame.now.eye);
    float slant = max(abs(frame.now.eye.z - at.z) / max(far, 1e-3), 0.02);
    return pressed(frame, hit, at, (thing.flags & BLOCK) != 0 ? clamp(2.0 * frame.spread * far / (slant * cell), 0.5, 2.5) : 0.5);
}

bool hole(Material *material, float2 uv, uint2 pixel, uint picture, uint salt)
{
    if (material.alpha == NONE) return false;
    float alpha = textures[NonUniformResourceIndex(material.alpha)].Sample(samplers[WRAP], uv * material.alpha_scale)[material.alpha_channel];
    // Half see-through is drawn half of the time. Sharp enough that a lash keeps its edge.
    Dice dice = Dice.roll(pixel, picture, salt);
    float width = max(fwidth(alpha), 1e-3);
    return saturate((alpha - material.clip) / width + 0.5) < dice.next() * 0.999 + 0.001;
}
