// Injection mouldings, stamped steel and the two compounds in the tread.
// Measurements are in the part's own space. The grain cannot swim as a foot
// leaves the snow or a loose part turns over in front of the camera.
import look;

struct Equipment : ILook
{
    float3 color; // 0.045 0.054 0.067
    float rough; // 0.36
    float metal; // 0
    float lacquer; // 0
    float pattern; // 0

    Surface look(Spot spot)
    {
        Surface o=Surface.of(spot);
        o.color=color;
        o.rough=rough;
        o.metal=metal;
        o.coat=lacquer;
        if(!spot.near) return o;
        float px=spot.pixel()*1000.0;
        float3 p=spot.rest*1000.0;
        float2 uv=p.xy+p.z*float2(0.692,-1.23);
        float fine=1-smoothstep(0.18,1.34,px);
        float detail=1-smoothstep(0.9,5.6,px);
        if(detail==0) return o;
        float swath=grain(uv*0.042);
        float dust=grain(uv*0.295);
        float wet=smoothstep(0.52,0.89,swath*0.59+dust*0.41);
        float2 nap=float2(grain(uv*1.82),grain(uv.yx*2.18+13.81))-0.5;
        float2 slope=nap*(0.081-0.037*metal)*fine;
        float scatter=0;
        float patch=0;
        float scrub=0;
        if(pattern==1)
        {
            // Alternating chevrons moulded into the rubber pads.
            float zig=abs(frac(uv.x/6.1)-0.5);
            float wave=sin(uv.y*2.84+zig*5.1+0.14*dust);
            float visible=1-smoothstep(0.32,1.1,px);
            float cut=smoothstep(0.22,0.93,wave)*visible;
            slope+=visible*float2(0.078*sign(frac(uv.x/6.1)-0.5),0.153)*wave;
            o.color*=1.17-0.47*cut;
            patch=0.07;
            scatter=0.19;
            scrub=0.045;
        }
        else if(pattern==2)
        {
            slope+=nap*0.375*fine;
            o.color*=0.839+0.25*dust+0.26*nap.x*fine;
            o.fuzz=0.121;
            o.specular=0.26;
        }
        else if(pattern==3)
        {
            float stripe=grain(uv*float2(0.21,6.6));
            slope.y+=0.069*(stripe-0.5)*fine;
            o.rough+=0.136*(stripe-0.5)*fine;
            scrub=0.073;
        }
        else
        {
            patch=pattern==4?0.121:0.036;
            scatter=0.049;
            scrub=0.058;
        }
        // Long, intermittent abrasion marks where a hard edge nicks plastic.
        float2 worn=float2(uv.x+uv.y*0.212,uv.y-uv.x*0.212);
        float scuff=smoothstep(0.82,0.974,grain(worn*float2(0.047,2.4)))*fine;
        slope.x+=0.07*scuff;
        o.color=o.color*(1+(dust-0.5)*scatter*detail)+scuff*scrub;
        o.rough=clamp(o.rough+detail*((dust-0.5)*0.061-wet*0.121+0.15*scuff),0.128,1.0);
        o.coat=saturate(o.coat+wet*patch*detail);
        o.normal=spot.bend(normalize(float3(slope,1.0)));
        return o;
    }
    float hashPoint(float2 p)
    {
        float3 v = frac(float3(p.x, p.y, p.x) * float3(0.1031, 0.1030, 0.0973));
        v += dot(v, v.yzx + 33.33);
        return frac((v.x + v.y) * v.z);
    }
    float grain(float2 p)
    {
        float2 i = floor(p), f = frac(p);
        f = f*f*(3-2*f);
        return lerp(lerp(hashPoint(i), hashPoint(i+float2(1,0)), f.x),
                    lerp(hashPoint(i+float2(0,1)), hashPoint(i+1), f.x), f.y);
    }

}
