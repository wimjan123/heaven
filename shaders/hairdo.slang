// Hair as it lies on the card. heaven-render/src/hair.rs holds the same structs.

// heaven_asset::pack::Strand and StrandPoint.
struct Strand
{
    float3 root;
    float span;
    uint triangle;
    uint16_t2 place;
    uint first;
    uint16_t2 root_uv;
    uint16_t3 guides;
    uint16_t seed;
    uint8_t3 shares;
    uint8_t count;
}

struct StrandPoint
{
    int16_t3 step;
    uint8_t along;
    uint8_t width;
}

// A simulated point, and how it turned since the pack was made.
struct GuidePoint
{
    float4 at;
    float4 turn;
}

struct Hairdo
{
    Strand *strands;
    StrandPoint *points;
    // Guides in the pack, in this picture and in the last one.
    float3 *rest;
    GuidePoint *now;
    GuidePoint *old;
    // The skin it grows on: its triangles, and its points in the pack.
    uint *skin_indices;
    float3 *skin_rest;
    uint2 *skin_frames;
    uint skin;
    uint each;
    uint first;
    // Strands that are drawn, out of how many, and metres they are thick. Fewer strands are wider.
    uint count;
    float width;
    float root_width;
    float tip_width;
    // Which volume holds its density.
    uint head;
    // What is left of the width for a strand that flies alone.
    float alone;
    uint spare;
}

// All hair of one head as a cloud. Its cells hold how many strands a ray meets on the way through one of them.
struct Head
{
    float3 low;
    float cell;
    uint3 cells;
    uint volume;
    // The thing with most of its hair, which says what colour the cloud has.
    uint thing;
    uint3 spare;
}
