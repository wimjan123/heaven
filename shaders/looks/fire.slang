// The hot blue root, incandescent core and carbon-orange tip of a wick flame.
import look;

struct Fire : ILook
{
    float3 color; // 1 1 1

    Surface look(Spot spot)
    {
        Surface surface = Surface.of(spot);
        float h = spot.uv.y;
        float front = saturate(dot(spot.normal,spot.view));
        float hot = smoothstep(0.10,0.87,front)*(1-smoothstep(0.35,1.0,h));
        float3 orange = lerp(float3(4.5,0.75,0.025),float3(35.,12.,1.4),hot);
        float3 energy = lerp(float3(0.1,0.38,1.6),orange,smoothstep(0.055,0.27,h));
        surface.color = 0;
        surface.specular = 0;
        surface.glow = energy*color*(0.6+0.4*front);
        return surface;
    }
}
