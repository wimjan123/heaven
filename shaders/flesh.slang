// Flesh that gives way to what it touches. heaven-render/src/flesh.rs holds the matching structs.
//
// Every point of skin has a core: a place inside the flesh, on the way from the skin to the bone that carries it. Skin never ends on the other
// side of something firm, seen from there. So a wall of a millimetre holds it back as well as a thick one, where the shortest way out would
// often be the wrong side.
import table;
import bed;

static const uint FIRM_BOX = 0;
static const uint FIRM_ROUND = 1;
static const uint FIRM_PILL = 2;
static const uint FIRM_TIGHT = 3;

// One hull that does not give way.
struct Firm
{
    // From where the points end up to the axes of the hull, and back. There a metre is a metre.
    float3x4 to;
    float3x4 from;
    // Half of a box, or the radius and half of the height.
    float3 size;
    uint kind;
    // How far it reaches from its own zero.
    float around;
    // For something tight around points: which way each of its sides looks, and how far it is from there.
    uint count;
    float4 *sides;

    // How far a place is outside, and which way that grows. A larger `round` rounds the edges of something tight.
    float4 off(float3 at, float round)
    {
        if (kind == FIRM_BOX)
        {
            float3 out = abs(at) - size, side = select(at < 0, -1.0, 1.0), past = max(out, 0);
            float far = length(past);
            if (far > 0) return float4(past * side / far, far);
            float most = max(out.x, max(out.y, out.z));
            return float4(out.x == most ? float3(side.x, 0, 0) : out.y == most ? float3(0, side.y, 0) : float3(0, 0, side.z), most);
        }
        if (kind == FIRM_ROUND)
        {
            float far = length(at.xy), up = at.z < 0 ? -1.0 : 1.0;
            float3 aside = float3(far > 1e-7 ? at.xy / far : float2(1, 0), 0);
            float2 out = float2(far - size.x, abs(at.z) - size.y);
            if (all(out > 0)) return float4((aside * out.x + float3(0, 0, up * out.y)) / length(out), length(out));
            return out.x > out.y ? float4(aside, out.x) : float4(0, 0, up, out.y);
        }
        if (kind == FIRM_PILL)
        {
            float3 there = at - float3(0, 0, clamp(at.z, -size.y, size.y));
            float far = length(there);
            return float4(far > 1e-7 ? there / far : float3(1, 0, 0), far - size.x);
        }
        float most = -1e9;
        float3 way = 0;
        for (uint i = 0; i < count; i++)
        {
            float far = dot(sides[i].xyz, at) - sides[i].w;
            if (far > most) { most = far; way = sides[i].xyz; }
        }
        if (!(round > 0)) return float4(way, most);
        // Near an edge two sides count together, and that makes it round.
        float sum = 0;
        way = 0;
        for (uint i = 0; i < count; i++)
        {
            float share = exp((dot(sides[i].xyz, at) - sides[i].w - most) / round);
            sum += share;
            way += sides[i].xyz * share;
        }
        return float4(way / sum, most + round * log(sum));
    }
}

struct Press
{
    Firm *firm;
    // Nothing when nobody worked them out. Then they lie straight below the skin.
    float3 *cores;
    // Room for the cores as they are in this picture, for keep.slang. Nothing when nobody comes after deform.slang.
    float3 *posed;
    // A ball around all of them. There are 32 at most.
    float3 middle;
    float around;
    uint count;
    uint spare;
}

// Metres. Skin hangs over an edge in a bow of about this size.
static const float DRAPES = 0.010;
// Skin that lies on something is so far in. That makes the start of a contact soft, and nobody sees it, because it is inside. What hangs over an
// edge keeps the same, or there would be a step where one goes over into the other. And it is never pushed faster than it goes in, or steep skin
// would fold.
static const float LEAST_IN = 0.0002;
// Skin beside a contact comes out by this share of how deep the flesh is pressed, over so many metres.
static const float SWELLS = 0.13, BESIDE_IT = 0.004, DEEPEST = 0.0025;
// Skin under clothes stays so far behind them, or both would lie on the same side of a thing and show through each other.
static const float WORN = 0.0012;
// How deep a core lies when nobody worked it out.
static const float CORE = 0.008;

// The side of a hull that somebody meets who goes from the core to the skin: which way it looks, and how far it is along that. `round` puts it so
// much further out, with its edges round. False when he meets nothing up to a little behind the skin.
bool side_of(Firm *firm, float3 core, float3 skin, float round, out float4 side)
{
    side = 0;
    float3 way = skin - core;
    float far = length(way);
    if (far < 1e-5) return false;
    way /= far;
    float4 off = firm.off(core, 0.25 * round);
    float3 at = core;
    if (off.w > 0)
    {
        round = min(round, 0.8 * off.w);
        // How far one is from a hull never bends down along a line, so each step stops before the hull and none goes past it.
        float gone = 0;
        for (uint i = 0; i < 10 && off.w - round > 2e-6; i++)
        {
            float nearer = -dot(off.xyz, way);
            if (nearer < 1e-3) return false;
            gone += (off.w - round) / nearer;
            if (gone > far + 2 * BESIDE_IT) return false;
            at = core + way * gone;
            off = firm.off(at, 0.25 * round);
        }
        if (off.w - round > 1e-4) return false;
    }
    // A core that is inside goes by the side that is nearest. Where it just came in that is the same one.
    float size = length(off.xyz);
    if (size < 1e-4) return false;
    side = float4(off.xyz / size, 0);
    side.w = dot(side.xyz, at) - off.w / size;
    return true;
}

// Skin at `skin` with its core, pushed back by all that is firm. `normal` is the way it looks when nothing touches it, and `worn` how much it is
// covered, from 0 to 1. So many metres below where it belongs it is tucked in under clothes. That may be deeper than its core, and says nothing
// about which side of a thing it is on, so whoever goes there from the core goes to where it belongs. `near` has a bit for each hull that is
// worth asking, and keeps those that are close enough to matter.
float3 pressed_back(Press *press, float3 core, float3 skin, float3 normal, float worn, float tucked, inout uint near)
{
    float3 swells = 0;
    float most = 0;
    uint left = near;
    near = 0;
    // The second time around for corners, where one side pushes it into the next. Then only what is still in counts.
    for (uint again = 0; again < 2 && left != 0; again++)
    {
        uint pushed = 0;
        for (uint rest = left; rest != 0; rest &= rest - 1)
        {
            uint i = firstbitlow(rest);
            Firm *firm = &press.firm[i];
            float3 there = mul(firm.to, float4(skin, 1)), inner = mul(firm.to, float4(core, 1));
            float3 before = there, out_by = 0;
            if (tucked > 0) out_by = mul(float3x3(firm.to[0].xyz, firm.to[1].xyz, firm.to[2].xyz), normal * tucked);
            float far = length(there + out_by - inner);
            float4 side;
            if (again == 0 && side_of(firm, inner, there + out_by, DRAPES, side))
            {
                float deep = side.w + worn * WORN - dot(side.xyz, there);
                if (deep > -BESIDE_IT) near |= 1u << i;
                if (deep > 0) there += side.xyz * (deep < 2 * LEAST_IN ? deep * deep / (4 * LEAST_IN) : deep - LEAST_IN);
                else if (deep > -BESIDE_IT)
                {
                    // Beside the contact. How deep the flesh is pressed there is what its way to the bone lacks of its length.
                    float3 way = (there + out_by - inner) / far;
                    float pressed = clamp(far - (dot(side.xyz, inner) - side.w), 0, DEEPEST);
                    float beside = -deep / BESIDE_IT, much = SWELLS * (1 - worn) * pressed * 6.75 * beside * square(1 - beside) * smoothstep(0.45, 0.75, -dot(way, side.xyz));
                    if (much > most)
                    {
                        float3 out = normalize(mul(float3x3(firm.to[0].xyz, firm.to[1].xyz, firm.to[2].xyz), normal));
                        out -= side.xyz * dot(out, side.xyz);
                        swells = mul(float3x3(firm.from[0].xyz, firm.from[1].xyz, firm.from[2].xyz), out * much);
                        most = much;
                    }
                }
            }
            if (side_of(firm, inner, there + out_by, 0, side))
            {
                float deep = side.w + worn * WORN - dot(side.xyz, there);
                if (deep > -BESIDE_IT) near |= 1u << i;
                if (deep > LEAST_IN) there += side.xyz * (deep - LEAST_IN);
            }
            if (any(there != before))
            {
                pushed++;
                skin += mul(float3x3(firm.from[0].xyz, firm.from[1].xyz, firm.from[2].xyz), there - before);
            }
        }
        if (again == 0) skin += swells;
        // One side by itself pushes it nowhere else.
        if (pushed == 0 || countbits(left) == 1) break;
    }
    return skin;
}

// The hulls that skin at a place may touch, a bit for each. Most skin is far from everything: a hull matters only when it is nearer to the core
// than the skin is, and a little.
uint near_ones(Press *press, float3 core, float3 skin)
{
    float3 middle = skin - press.middle;
    float around = press.around + length(skin - core) + DRAPES;
    if (dot(middle, middle) > around * around) return 0;
    uint near = 0;
    for (uint i = 0; i < press.count; i++)
    {
        Firm *firm = &press.firm[i];
        float3 inner = mul(firm.to, float4(core, 1));
        float far = length(mul(firm.to, float4(skin, 1)) - inner) + DRAPES, reach = firm.around + far;
        if (dot(inner, inner) < reach * reach && firm.off(inner, 0).w < far) near |= 1u << i;
    }
    return near;
}

// The same for a point with all that belongs to it.
void press_back(Press *press, float3 core, float worn, float tucked, inout float3 at, inout float3 normal, inout float3 tangent)
{
    uint near = near_ones(press, core, tucked > 0 ? at + normal * tucked : at);
    if (near == 0) return;
    float3 back = pressed_back(press, core, at, normal, worn, tucked, near);
    if (near == 0) return;
    // Two places beside it say how the skin lies now.
    static const float STEP = 0.0005;
    float3 other = cross(normal, tangent);
    uint both = near;
    float3 one = pressed_back(press, core, at + tangent * STEP, normal, worn, tucked, both) - back;
    both = near;
    float3 two = pressed_back(press, core, at + other * STEP, normal, worn, tucked, both) - back;
    if (any(back != at) || any(abs(one - tangent * STEP) > 1e-6) || any(abs(two - other * STEP) > 1e-6))
    {
        float3 up = cross(one, two);
        float size = length(up) / (STEP * STEP);
        // Skin that is squeezed to nothing says little about where it looks.
        normal = normalize(lerp(normal, up / max(size * STEP * STEP, 1e-20), saturate(size * 4 - 0.4)));
        tangent = squared(one / STEP, normal);
        at = back;
    }
}
