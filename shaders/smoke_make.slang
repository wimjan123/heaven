// What smoke needs before it can be drawn: its billows, how far each beam gets, and the light in it. That light is kept in the
// world and not in the picture, so it stays calm while the camera turns.
import table;
import frame;
import look;
import corner;
import light;
import trace;
import lamp;
import bounce;
import smoke;
import air;

struct Push
{
    Frame *frame;
    uint which;
    // How many answers are asked at once, for smoke that nobody saw before.
    uint asks;
    uint3 cells;
    // One of so many spots is asked again in this picture.
    uint every;
    // The picture of clouds, and its side.
    uint out;
    uint side;
}
[[vk::push_constant]] Push push;

uint3 hashed(uint3 it)
{
    // Three numbers out of three (Jarzynski and Olano, 2020).
    it = it * 1664525u + 1013904223u;
    it.x += it.y * it.z; it.y += it.z * it.x; it.z += it.x * it.y;
    it ^= it >> 16u;
    it.x += it.y * it.z; it.y += it.z * it.x; it.z += it.x * it.y;
    return it;
}

float slope_noise(float3 at, uint many, uint salt)
{
    float3 cell = floor(at), f = at - cell, u = f * f * f * (f * (f * 6 - 15) + 10);
    float sum[8];
    for (uint i = 0; i < 8; i++)
    {
        uint3 side = uint3(i & 1, i >> 1 & 1, i >> 2);
        uint3 it = hashed((uint3(cell) + side) % many + salt * 131u);
        float3 way = normalize(float3(it >> 8) / 8388608.0 - 1.0 + 1e-4);
        sum[i] = dot(way, f - float3(side));
    }
    return lerp(lerp(lerp(sum[0], sum[1], u.x), lerp(sum[2], sum[3], u.x), u.y), lerp(lerp(sum[4], sum[5], u.x), lerp(sum[6], sum[7], u.x), u.y), u.z);
}

// Round cells that touch, bright in their middle.
float puffs(float3 at, uint many, uint salt)
{
    float3 cell = floor(at), f = at - cell;
    float best = 1e9;
    for (int z = -1; z <= 1; z++) for (int y = -1; y <= 1; y++) for (int x = -1; x <= 1; x++)
    {
        int3 side = int3(x, y, z);
        uint3 it = hashed(uint3(int3(cell) + side + int(many)) % many + salt * 131u);
        float3 off = float3(side) + float3(it >> 8) / 16777216.0 - f;
        best = min(best, dot(off, off));
    }
    return 1 - sqrt(best);
}

[shader("compute")]
[numthreads(4, 4, 4)]
void clouds(uint3 id : SV_DispatchThreadID)
{
    if (any(id >= push.side)) return;
    float3 at = (float3(id) + 0.5) / push.side;
    float soft = 0, size = 0.5;
    for (uint i = 0; i < 4; i++) { uint many = 4u << i; soft += slope_noise(at * many, many, 1 + i) * size; size *= 0.5; }
    float round = puffs(at * 4, 4, 9) * 0.6 + puffs(at * 8, 8, 10) * 0.28 + puffs(at * 16, 16, 11) * 0.12;
    float many = saturate(0.5 + soft * 0.95 + (round - 0.45) * 0.55);
    float3 way;
    for (uint i = 0; i < 3; i++) way[i] = saturate(0.5 + slope_noise(at * 4, 4, 20 + i) * 0.8 + slope_noise(at * 8, 8, 30 + i) * 0.35);
    written_volumes[push.out][id] = float4(many, way);
}

// A square of rays out of a lamp, as wide as its beam.
static const uint WIDE = 64;

[shader("compute")]
[numthreads(8, 8, 1)]
void beams(uint3 id : SV_DispatchThreadID)
{
    Frame *frame = push.frame;
    Smoke *smoke = (Smoke *)frame.smoke;
    uint which = id.x / WIDE;
    if (which >= smoke.beam_count || id.y >= WIDE) return;
    notes = frame.wishes;
    Lamp lamp = frame.lamps[smoke.beams[which]];
    float3 one, two;
    across(lamp.ahead, one, two);
    float slope = sqrt(max(1 - lamp.outer * lamp.outer, 0.0)) / max(lamp.outer, 0.05);
    float2 side = ((float2(id.x % WIDE, id.y) + 0.5) / WIDE * 2 - 1) * slope;
    float3 way = normalize(lamp.ahead + one * side.x + two * side.y);
    Dice dice = Dice.roll(id.xy, 0, 41);
    Hit hit;
    float distance;
    float begin = max(lamp.housing, 0.02);
    if (!closest(frame, lamp.at + way * begin, way, lamp.reach, dice, hit, distance)) distance = lamp.reach;
    images[smoke.reach_out][id.xy] = float4(distance + begin, 0, 0, 0);
}

[shader("compute")]
[numthreads(4, 4, 4)]
void light(uint3 id : SV_DispatchThreadID)
{
    Frame *frame = push.frame;
    // Light that is known already changes slowly, so only a share of it is asked again in each picture. Whoever is asked stands side by
    // side here, because the card takes them by the group.
    uint across_it = push.cells.x / push.every, flat = id.x + id.y * 4 + id.z * 16, row = flat / across_it;
    id = uint3(flat % across_it * push.every, row % push.cells.y, row / push.cells.y);
    id.x += (3 * id.y + 5 * id.z + frame.number) % push.every;
    if (any(id >= push.cells)) return;
    notes = frame.wishes;
    Smoke *smoke = (Smoke *)frame.smoke;
    Plume *plume = &smoke.plumes[push.which];
    float3 size = plume.light_size / plume.light_cells;
    float3 at = plume.light_low + (float3(id) + 0.5) * size;
    int3 out = int3(plume.light_at) + int3(id);
    uint asks = push.asks;
    if ((plume.flags & MOVED) != 0)
    {
        // The box went along with whoever looks. What was known goes along, and only what is new is asked, at its far side.
        float3 cell = (at - plume.old_low) / plume.old_size * plume.light_cells;
        if (all(cell > 0) && all(cell < plume.light_cells))
        {
            // A little inside, or rounding lets the filter reach into the box beside it, which is written at the same time.
            float3 place = (clamp(cell, 0.51, plume.light_cells - 0.51) + plume.old_at) / float3(256, 192, 24);
            written_volumes[smoke.light_out][out] = volumes[smoke.light].SampleLevel(samplers[CLAMP], place, 0);
            written_volumes[smoke.way_out][out] = volumes[smoke.way].SampleLevel(samplers[CLAMP], place, 0);
            return;
        }
        asks = 3;
    }
    Dice dice = Dice.roll(id.xy + id.z * 97 + push.which * 1021, frame.number, 43);
    float widest = max(size.x, max(size.y, size.z));

    // Lamps without a shadow are known at once, and of the others one is asked.
    float3 sure = 0, sure_way = 0, asked = 0, asked_way = 0, around_here = 0, around_way = 0;
    LampsHere here = LampsHere.of(frame, at);
    for (uint ask = 0; ask < asks; ask++)
    {
        float total = 0, chosen = 0;
        uint which = NONE;
        for (uint n = 0; n < here.count; n++)
        {
            uint i = here.lamp(n);
            Lamp lamp = frame.lamps[i];
            // A beam is worked out for every pixel, because it is sharper than this.
            if (lamp.people_only != 0 || (lamp.shadow & 2) != 0) continue;
            float3 toward;
            float distance;
            float3 it = shine(lamp, at, toward, distance);
            // Right beside a bulb one spot would stand for all the air around it.
            if (lamp.kind != SUN) it *= square(distance) / (square(distance) + 0.4 * square(widest));
            if (all(it <= 0)) continue;
            if (lamp.shadow == 0)
            {
                if (ask == 0) { sure += it; sure_way += toward * luminance(it); }
                continue;
            }
            float worth = luminance(it);
            total += worth;
            if (dice.next() * total < worth) { which = i; chosen = worth; }
        }
        if (which != NONE)
        {
            Lamp lamp = frame.lamps[which];
            float3 toward;
            float distance, share;
            float3 it = shine(lamp, at, toward, distance) * (total / chosen);
            if (lamp.kind != SUN) it *= square(distance) / (square(distance) + 0.4 * square(widest));
            float3 way = aim(lamp, at, dice, distance, share);
            if (!blocked(frame, at, way, distance - max(lamp.housing, 0.002), SHADOWS, dice)) { asked += it * share; asked_way += way * luminance(it * share); }
        }
        // What the walls, the signs and the sky give back.
        float z = dice.next() * 2 - 1, phi = 2 * PI * dice.next(), r = sqrt(1 - z * z);
        float3 way = float3(r * cos(phi), r * sin(phi), z);
        float distance;
        float3 back = min(look_along(frame, at, way, 0.2, false, false, dice, distance), 20.0 / frame.exposure) * (4 * PI);
        around_here += back;
        around_way += way * luminance(back);
    }
    float3 sum = sure + (asked + around_here) / asks;
    float3 way = sure_way + (asked_way + around_way) / asks;
    if (any(isnan(sum)) || any(isnan(way))) return;

    float4 old = written_volumes[smoke.light_out][out], old_way = written_volumes[smoke.way_out][out];
    // It follows a lamp that goes on or off within two seconds.
    float known = asks > 1 ? 0 : clamp(old.a, 0.0, 124.0 / push.every);
    float share = asks > 1 ? 1 : 1 / (known + 1);
    // As light on a screen, so that half precision is enough everywhere.
    written_volumes[smoke.light_out][out] = float4(lerp(old.rgb, sum * frame.exposure, share), asks > 1 ? asks : known + 1);
    written_volumes[smoke.way_out][out] = float4(lerp(old_way.xyz, way * frame.exposure, share), 0);
}
