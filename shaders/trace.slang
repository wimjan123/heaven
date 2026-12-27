// Rays, and what they meet.
import table;
import frame;
import look;
import corner;
import surface;

// Who sees a thing. heaven-render/src/shared.rs uses the same numbers.
static const uint SEEN = 1;
static const uint SHADOWS = 2;
static const uint ROOFS = 4;
// On top of the first two for something that is thin cloth, at least in part.
static const uint VEILS = 8;
// Not for what is seen through such cloth on the same person. gather.slang already took the light away that stays in it, so its own
// rays pass it. Otherwise one would see in her skin where that begins.
static bool meets_thin = true;

bool meets(Frame *frame, Hit hit) { return meets_thin || (material_of(frame, hit).flags & VEIL) == 0; }

// Ground below a patch that gives way is not there for rays either, or it would keep the light out of every print.
bool taken(Frame *frame, Hit hit)
{
    Thing *thing = &frame.things[hit.thing];
    if ((thing.flags & UNDER) == 0) return false;
    uint3 index = corners_of(thing, hit);
    float3 a = point_of(thing, index.x), b = point_of(thing, index.y), c = point_of(thing, index.z);
    return pressed(frame, hit, mul(thing.place, float4(mix3(a, b, c, hit.inside), 1)), 0.5);
}

// Where to write which blocks the rays meet. Only the passes whose rays end up in the picture set it.
static uint *notes = nullptr;

// The card walks for ever along a ray that is no number, and takes the whole screen down with it.
bool sound(float3 from, float3 to_unit)
{
    float size = dot(to_unit, to_unit);
    return size > 0.5 && size < 2.0 && all(abs(from) < 1e5);
}

// Metres. Closer to where a ray begins a coarse shape says nothing: it is the cloth itself, or cloth that lies on her there.
static const float BESIDE = 0.025;
// Metres. Two sides of one cloth closer together than this are one sheet.
static const float SAME = 0.001;

// Whether something is in between. Hair and glass are asked separately.
bool blocked(Frame *frame, float3 from, float3 to_unit, float far, uint mask, inout Dice dice)
{
    if (!sound(from, to_unit) || !(far > 0)) return false;
    RayDesc ray = { from, 0.0, to_unit, min(far, 1e5) };
    for (uint again = 0; again < 2; again++)
    {
        RayQuery<RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH> query;
        query.TraceRayInline(tops[0], RAY_FLAG_NONE, mask, ray);
        while (query.Proceed())
        {
            if (query.CandidateType() != CANDIDATE_NON_OPAQUE_TRIANGLE) continue;
            Hit hit = { query.CandidateInstanceID(), query.CandidateGeometryIndex(), query.CandidatePrimitiveIndex(), query.CandidateTriangleBarycentrics() };
            if (taken(frame, hit)) continue;
            if (meets(frame, hit) && there(frame, hit, to_unit, dice.next())) query.CommitNonOpaqueTriangleHit();
        }
        if (query.CommittedStatus() == COMMITTED_NOTHING) return false;
        Thing *thing = &frame.things[query.CommittedInstanceID()];
        if (query.CommittedRayT() >= BESIDE || (thing.flags & COARSE) == 0)
        {
            saw(notes, thing, MET);
            return true;
        }
        ray.TMin = BESIDE;
        if (ray.TMax <= BESIDE) return false;
    }
    return true;
}

bool closest(Frame *frame, float3 from, float3 to_unit, float far, inout Dice dice, out Hit hit, out float distance)
{
    hit = { 0, 0, 0, float2(0) };
    distance = far;
    if (!sound(from, to_unit) || !(far > 0)) return false;
    RayDesc ray = { from, 0.0, to_unit, min(far, 1e5) };
    for (uint again = 0; again < 2; again++)
    {
        RayQuery<RAY_FLAG_NONE> query;
        query.TraceRayInline(tops[0], RAY_FLAG_NONE, SEEN, ray);
        while (query.Proceed())
        {
            if (query.CandidateType() != CANDIDATE_NON_OPAQUE_TRIANGLE) continue;
            Hit maybe = { query.CandidateInstanceID(), query.CandidateGeometryIndex(), query.CandidatePrimitiveIndex(), query.CandidateTriangleBarycentrics() };
            if (taken(frame, maybe)) continue;
            if (meets(frame, maybe) && there(frame, maybe, to_unit, dice.next())) query.CommitNonOpaqueTriangleHit();
        }
        distance = query.CommittedRayT();
        hit = { query.CommittedInstanceID(), query.CommittedGeometryIndex(), query.CommittedPrimitiveIndex(), query.CommittedTriangleBarycentrics() };
        if (query.CommittedStatus() != COMMITTED_TRIANGLE_HIT) return false;
        Thing *thing = &frame.things[hit.thing];
        if (distance >= BESIDE || (thing.flags & COARSE) == 0 || ray.TMin > 0 || far <= BESIDE)
        {
            saw(notes, thing, MET);
            return true;
        }
        ray.TMin = BESIDE;
    }
    return false;
}

// The next cloth that one sees through between here and `far`, behind a sheet of the thing `last`.
bool next_veil(Frame *frame, float3 from, float3 to_unit, float far, uint last, out Hit hit, out float distance)
{
    hit = { 0, 0, 0, float2(0) };
    distance = far;
    if (!sound(from, to_unit) || !(far > 0)) return false;
    RayDesc ray = { from, 0.0, to_unit, min(far, 1e5) };
    RayQuery<RAY_FLAG_CULL_OPAQUE> query;
    query.TraceRayInline(tops[0], RAY_FLAG_NONE, VEILS, ray);
    while (query.Proceed())
    {
        if (query.CandidateType() != CANDIDATE_NON_OPAQUE_TRIANGLE) continue;
        Hit maybe = { query.CandidateInstanceID(), query.CandidateGeometryIndex(), query.CandidatePrimitiveIndex(), query.CandidateTriangleBarycentrics() };
        if (maybe.thing == last && query.CandidateTriangleRayT() < SAME) continue;
        if ((material_of(frame, maybe).flags & VEIL) != 0) query.CommitNonOpaqueTriangleHit();
    }
    distance = query.CommittedRayT();
    hit = { query.CommittedInstanceID(), query.CommittedGeometryIndex(), query.CommittedPrimitiveIndex(), query.CommittedTriangleBarycentrics() };
    return query.CommittedStatus() == COMMITTED_TRIANGLE_HIT;
}

// Start a ray a little off the surface, further away where numbers get coarse.
// `loose` is how far what rays meet may stick out over what was drawn.
float3 lift(float3 at, float3 flat, float3 to_unit, float loose = 0)
{
    float size = max(max(abs(at.x), abs(at.y)), max(abs(at.z), 1.0));
    return at + flat * (dot(flat, to_unit) >= 0 ? size * 2e-4 + loose : -size * 2e-4 - loose);
}
