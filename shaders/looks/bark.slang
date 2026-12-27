// The grooves of the Alpine fir bark follow the trunk, including a branch
// after it snaps. All scales are in metres in the wood's unrotated space.
import look;

struct Bark : ILook
{
    float3 color; // 0.091 0.046 0.025

    Surface look(Spot spot)
    {
        Surface surface=Surface.of(spot);
        float2 uv=spot.uv1;
        float basin=fissure(uv*float2(9,3));
        float ridges=fissure(uv*float2(56,12)+basin);
        float cuts=fissure(uv*float2(230,52)+2*ridges);
        float shadow=smoothstep(0.2,0.57,ridges+0.22*(cuts-0.5));
        surface.color=color*(0.62+basin)*(0.31+shadow*0.68)*(0.74+0.54*cuts);
        surface.rough=0.93;
        surface.specular=0.18;
        if (spot.near)
        {
            float2 slope=float2(ridges-0.5,cuts-0.5);
            surface.normal=spot.bend(normalize(float3(slope,1.35)));
        }
        return surface;
    }
    float seed(float2 p)
    {
        float3 v=frac(float3(p,p.x)*float3(0.1031,0.1030,0.0973));
        v+=dot(v,v.zxy+31.7);
        return frac((v.x+v.z)*v.y);
    }

    float fissure(float2 uv)
    {
        float2 i=floor(uv);
        float2 f=frac(uv);
        float2 t=f*f*(3-2*f);
        return lerp(lerp(seed(i),seed(i+float2(1,0)),t.x),lerp(seed(i+float2(0,1)),seed(i+1),t.x),t.y);
    }

}
