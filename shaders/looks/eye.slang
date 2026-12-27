import look;

// How far the surface leans away from where the eye looks, in radians, for a place `far` from the middle of the picture.
float leaning(float far)
{
    // Measured on the mesh: a small round cornea on a large round eye.
    static const float2 known[9] = { float2(0, 0), float2(0.047, 0.225), float2(0.083, 0.427), float2(0.121, 0.562), float2(0.162, 0.612), float2(0.199, 0.66), float2(0.245, 0.768), float2(0.292, 0.916), float2(0.378, 1.325) };
    for (int i = 1; i < 9; i++) if (far < known[i].x) return lerp(known[i - 1].y, known[i].y, (far - known[i - 1].x) / (known[i].x - known[i - 1].x));
    return 1.325;
}

// How far below the top of the cornea it is there, in metres.
float below(float far)
{
    static const float2 known[6] = { float2(0, 0), float2(0.047, 0.00023), float2(0.083, 0.0007), float2(0.121, 0.0015), float2(0.162, 0.0025), float2(0.199, 0.0035) };
    for (int i = 1; i < 6; i++) if (far < known[i].x) return lerp(known[i - 1].y, known[i].y, (far - known[i - 1].x) / (known[i].x - known[i - 1].x));
    return 0.0035;
}

// An eyeball. The mesh has the bulge of a real cornea, so a look into the eye is bent there and lands on an iris that lies
// flat behind it, as far behind as it does in a real eye.
struct Eye : ILook
{
    // The white with its veins, seen from the front. The middle of the picture is where the eye looks.
    Tex white_map;
    Tex white_normal;
    // The iris alone, with its rim at `iris_edge` of the picture.
    Tex iris_map;
    Tex iris_normal;
    float3 white_tint; // 1.2 1.13 1.07
    // Above one, because a cornea gathers light on the iris.
    float3 iris_tint; // 1.1 1.08 1.03
    // How wide the iris is in the picture of the white, and where its rim lies in its own picture.
    float iris_size; // 0.148
    float iris_edge; // 0.455
    // Metres for one whole picture. The same for every MetaHuman.
    float width; // 0.0393
    // Millimetres from the top of the cornea to the iris.
    float depth; // 2.9
    // How much the cornea bends light.
    float bends; // 1.376
    // Darker and smaller or lighter and larger: 1 leaves the pupil as it was painted.
    float pupil; // 1.22
    // The dark rim around the iris: how dark, and how soft its outer side is.
    float rim; // 0.42
    float rim_soft; // 0.28
    // How deep the bowl of the iris is. It decides how light gathers on the side away from the lamp.
    float bowl; // 0.55
    float relief; // 1
    float wet_rough; // 0.07
    float wet_specular; // 0.8
    // The white gets redder and darker towards the corners.
    float3 corner_tint; // 0.8 0.5 0.46
    float corner; // 0.8

    Surface look(Spot spot)
    {
        Surface surface = Surface.of(spot);
        surface.model = EYE;
        surface.rough = wet_rough;
        surface.specular = wet_specular;

        float2 from_middle = spot.uv - 0.5;
        float far = length(from_middle);
        float2 way = far > 1e-5 ? from_middle / far : float2(1, 0);
        // Outwards over the surface, and from there where the eye itself looks.
        float3 out = normalize(spot.tangent * way.x + spot.bitangent * way.y);
        float sine, cosine;
        sincos(leaning(far), sine, cosine);
        float3 axis = normalize(spot.normal * cosine - out * sine);
        float3 right = normalize(spot.tangent - axis * dot(spot.tangent, axis));
        float3 up = cross(axis, right) * (dot(cross(spot.normal, spot.tangent), spot.bitangent) < 0 ? -1.0 : 1.0);

        // Down through the cornea to the plane of the iris.
        float3 into = refract(-spot.view, spot.normal, 1.0 / bends);
        float left = max(depth * 1e-3 - below(far), 0.0);
        float3 move = into * (left / max(-dot(into, axis), 0.25));
        float2 landed = from_middle + float2(dot(move, right), dot(move, up)) / width;
        float inside = length(landed) / iris_size;

        // The rim is soft and a little uneven, because the white grows over it.
        float white = smoothstep(1.0 - rim_soft * 0.5, 1.0 + rim_soft, inside);
        float cover = smoothstep(iris_size * (1.0 - rim_soft * 0.3), iris_size * (1.0 + rim_soft), far);
        white = max(white, cover);

        float3 pale = spot.read(white_map).rgb * white_tint;
        float side = smoothstep(0.19, 0.4, far);
        pale *= lerp(1.0, corner_tint, side * corner);

        // A wider pupil pulls the inside of the iris out and leaves the rim.
        float2 on_iris = landed / iris_size;
        float open = lerp(1.0 / max(pupil, 0.2), 1.0, saturate(inside));
        float2 uv = on_iris * open * iris_edge + 0.5;
        float shrink = iris_edge / iris_size * 1.0;
        float3 colored = iris_map.sample(uv, spot.uv_across * shrink, spot.uv_down * shrink).rgb * iris_tint;
        colored *= lerp(1.0, 1.0 - rim, smoothstep(0.72, 1.0, inside));
        colored = inside < 1.25 ? colored : colored * (1.0 - rim);

        surface.color = lerp(colored, pale, white);
        // Lean towards the middle, more at the rim. Light from one side then lands on the other, as it does in a real eye.
        float2 grain = iris_normal.given() ? (iris_normal.sample(uv, spot.uv_across * shrink, spot.uv_down * shrink).xy * 2.0 - 1.0) * relief : 0;
        float2 lean = -on_iris * bowl + grain;
        float3 iris_faces = normalize(axis + right * lean.x + up * lean.y);
        float2 vein = white_normal.given() ? spot.read(white_normal).xy * 2.0 - 1.0 : 0;
        float3 white_faces = normalize(spot.normal + (spot.tangent * vein.x + spot.bitangent * vein.y) * 0.5 * white);
        surface.along = normalize(lerp(iris_faces, white_faces, white));
        // Only the white is bumpy. The cornea is the smoothest thing on a body.
        surface.normal = normalize(lerp(spot.normal, white_faces, white * 0.6));
        surface.rough = lerp(wet_rough, wet_rough * 2.2, white);
        // The iris is lit through the cornea, the white through its own skin.
        surface.fuzz = 1.0 - white;
        return surface;
    }
}
