// Snow at three scales. Drift, compressed corduroy and sparkling grains are
// evaluated in world metres. On the high ridges, snow gives way to exposed rock.
import look;
import crumbs;

struct Snow : ILook
{
    float3 color; // 0.79 0.845 0.91
    float alpine; // 0
    float groomed; // 0
    float track; // 0

    Surface look(Spot spot)
    {
        Surface surface = Surface.of(spot);
        float3 p = spot.at;
        float2 uv = p.xy + float2(0.43, -0.83)*p.z;
        float broad = field(uv * 0.91);
        float roll = field(uv * float2(2.4, 8.2));
        float pixel = spot.pixel();
        float3 n = spot.normal;
        float rock = 0;
        float2 slope = 0;
        float glint = 0;
        float powder = 0;
        float compression = track;
        float shade = 0.935 + broad * 0.065;
        if (alpine > 0.5)
        {
            float ledge = field(float2(p.x*0.23 + p.y*0.21, p.z*0.64 - p.y*0.12));
            float crag = field(uv * 0.09);
            float elevation = abs(n.z) + 0.35*(crag-0.5) + 0.39*(ledge-0.5);
            rock = 1 - smoothstep(0.41, 0.57, elevation);
            slope += float2(broad-0.5,ledge-0.5)*(0.16+rock*0.46);
            shade *= 0.76 + 0.24 * crag;
        }
        else if (spot.near)
        {
            slope = 0.076 * (float2(broad,roll) - 0.5);
            // Spend the fine samples only where the lens resolves the grains.
            if (pixel < 0.051)
            {
                float2 ridge = float2(field(uv*39.4),field(uv.yx*57.1+14.2));
                slope += (ridge-0.5)*0.093*(1-smoothstep(0.012,0.051,pixel));
            }
            if (pixel < 0.015)
            {
                float2 fine = uv * float2(132.0,98.0);
                float grit = field(fine);
                float detail = 1 - smoothstep(0.003,0.015,pixel);
                slope += (float2(grit,field(fine + 31.7)) - 0.5)*detail*0.138;
                powder = detail*(0.6*grit-0.3);
                float sparkle = 0;
                if (pixel < 0.0029)
                {
                    float fleck = 1-smoothstep(0.00043,0.0029,pixel);
                    float2 ice = float2(field(uv*738),field(uv.yx*557+2.42));
                    slope += (ice-0.5)*fleck*0.252;
                    powder += detail*0.4*(ice.x-0.5)*fleck;
                    float3 facet = normalize(float3((ice-0.5)*1.53,1.0));
                    float3 halfVector = normalize(spot.view+normalize(float3(-0.092,0.968,0.115)));
                    glint = pow(saturate(dot(facet,halfVector)), 187.0)*fleck;
                    sparkle = fleck*(ice.y-0.5)*0.166;
                }
                shade *= 1.0+sparkle+detail*(grit-0.5)*0.083;
                shade *= 0.952 + 0.048*roll + 0.052*(grit-0.5)*detail;
            }
            else shade *= 0.952 + 0.048*roll;

            float packed = groomed * (1-smoothstep(1.0, 7.3,abs(p.x)));
            // The packed strip shares the wind crust of the snow around it.
            // Keep the summit, lens insert, tree snow and boot impressions separate.
            if (groomed > 0.5 && p.y < -2.0)
            {
                float downhill = smoothstep(2.0,8.0,-p.y);
                float2 acrossWind = float2(0.981,-0.196);
                float2 wind = float2(-acrossWind.y,acrossWind.x);
                float2 drift = float2(dot(p.xy,acrossWind),dot(p.xy,wind));
                // At grazing angles a long pixel can still resolve a narrow ridge
                // running along it. Filter each scale across its short axis.
                float span = max(abs(dot(spot.across.xy,acrossWind)),abs(dot(spot.down.xy,acrossWind)));
                float footprint = max(span,pixel*0.25);
                float wide = downhill*(1-smoothstep(0.065,0.25,footprint));
                float fine = downhill*(1-smoothstep(0.019,0.078,footprint));
                float3 bank = relief(drift*float2(3.1,0.64) + float2(0.59*broad,0.0));
                float3 crust = relief(drift*float2(11.4,2.1) + float2(bank.x,0.37*broad));
                float exposure = 1.0-0.45*packed;
                float crest = smoothstep(0.32,0.79,bank.x);
                float2 tilt = bank.yz*(0.11+0.13*crest)*wide + crust.yz*0.15*fine;
                float2 bump = -(acrossWind*tilt.x + wind*tilt.y*0.2)*exposure;
                slope += float2(dot(bump,spot.tangent.xy),dot(bump,spot.bitangent.xy));
                shade *= 1 + exposure*((crest-0.5)*0.14*wide + (crust.x-0.5)*0.16*fine);
                powder += exposure*(crest-0.5)*wide;
                packed *= 1 - downhill*(0.19+0.75*crest);

                if (track > 0.0)
                {
                    // Broken packed bed with a pair of crumbly lips. Use world
                    // position along the cut so a new mesh segment has no seam.
                    float edge = 2*abs(spot.uv.x-0.5);
                    float wear = saturate(0.52+(broad-0.5)*0.94+(roll-0.5)*0.68+(crust.x-0.5)*0.76*fine);
                    float bed = 1-smoothstep(0.27,0.78,edge+(wear-0.5)*0.31);
                    float lip = 1-smoothstep(0.02,0.25,abs(edge-0.76));
                    compression = track*bed*(0.36+0.64*wear);
                    shade *= 1 - bed*(0.05+0.32*wear) + lip*(0.035+0.13*wear);
                    slope.x -= (spot.uv.x-0.5)*bed*(0.24+0.48*wear);
                    packed *= 1 - bed;
                }
            }
            else if (track > 0.0)
            {
                float groove = smoothstep(0.17,0.48,abs(spot.uv.x-0.5));
                slope.x += (spot.uv.x-0.5)*0.43;
                shade *= 0.75 + groove*0.25;
            }
            float groom = sin((p.x + 0.11*sin(p.y*0.54) + 0.003*(roll-0.5)) * 127.);
            slope.x += packed * groom * 0.042 * (1-smoothstep(0.016,0.055,pixel));
        }
        surface.color = lerp(color, float3(0.050,0.061,0.081)*(0.5+roll),rock)*shade;
        surface.rough = lerp(0.785,0.524,compression)+powder*0.09-glint*0.468;
        surface.specular = 0.286+0.44*glint;
        surface.color *= 1+0.33*glint;
        surface.fuzz = 0.053;
        surface.normal = spot.bend(normalize(float3(slope,1.0)));
        if (spot.gives) surface = trodden(surface, spot, rock);
        return surface;
    }

    // Snow that somebody pressed is smooth and firm, and light goes deeper into it, so it is darker and bluer. What broke off around it lies
    // there in crumbs whose fresh crystals catch the light.
    Surface trodden(Surface surface, Spot spot, float rock)
    {
        float pixel = pixel_of(spot);
        float touched = smoothstep(0.0, 0.0012, abs(spot.high) + spot.packed * 0.02);
        float firm = smoothstep(0.03, 0.55, spot.packed), sunk = smoothstep(0.002, 0.03, -spot.high);
        float fresh = smoothstep(0.0004, 0.005, spot.high) * (1 - firm);
        float torn = saturate(fresh + 0.55 * smoothstep(0.5, 1.6, spot.lean) * (1 - 0.6 * firm));
        float3 p = spot.at, normal = spot.normal;
        float hollow = 1, shade = 1;
        if (spot.near)
        {
            float seen = seen_of(0.022, pixel);
            float4 uneven = swells(p / 0.022);
            normal = leant(normal, uneven.yzw * ((0.07 + 0.12 * torn) * seen));
            shade += uneven.x * 0.03 * seen;
            if (torn > 0.01)
            {
                float4 crumb = broken(p / 0.013, pixel, 0.013);
                normal = leant(normal, crumb.yzw * (0.42 * torn));
                hollow *= lerp(1, 0.7 + 0.3 * smoothstep(0.1, 0.5, crumb.x), torn);
            }
            seen = seen_of(0.0014, pixel);
            if (seen > 0)
            {
                Lump lump = Lump.at(p / 0.0014 + 5.1);
                normal = rounded(normal, lump.way, seen * lerp(0.26, 0.10, firm));
                shade += (lump.own - 0.5) * 0.08 * seen;
            }
        }
        // Single crystals that lie flat to somewhere, each its own way. From afar there are too many in a pixel to tell.
        float flat = 0;
        float twinkle = spot.near ? seen_of(0.0022, pixel) * (0.35 + 0.65 * torn) : 0;
        if (twinkle > 0)
        {
            float3 dice = scattered(int3(floor(p / 0.0011)) + 77);
            if (dice.x > 0.985)
            {
                flat = twinkle;
                normal = normalize(normal + (float3(dice.yz, frac(dice.x * 911.0)) - 0.5) * 1.1);
            }
        }
        float3 color = this.color * (0.97 * shade) * lerp(1, float3(0.86, 0.92, 0.985), max(firm, 0.6 * sunk)) * lerp(1, hollow, 0.35);
        float much = touched * (1 - rock);
        surface.color = lerp(surface.color, color, much);
        surface.rough = lerp(surface.rough, lerp(lerp(0.82, 0.6, firm), 0.2, flat), much);
        surface.specular = lerp(surface.specular, lerp(0.3, 1.0, flat), much);
        surface.occlusion = lerp(surface.occlusion, hollow, much);
        // Loose snow on top keeps the frost that all of it has. That is seen from above, and would be drawn out down a wall.
        float level = 1 - smoothstep(0.35, 0.9, spot.lean);
        surface.normal = normalize(lerp(surface.normal, normalize(normal + (surface.normal - spot.normal) * (0.55 * (1 - firm) * level)), much));
        return surface;
    }

    float flake(float2 p)
    {
        float3 a = frac(p.xyx * float3(0.1031,0.1030,0.0973));
        a += dot(a,a.yzx+33.33);
        return frac((a.x+a.y)*a.z);
    }

    // Height and its two analytic derivatives from the same four samples.
    float3 relief(float2 p)
    {
        float2 i=floor(p), t=frac(p);
        float2 gradient=6*t*(1-t);
        t=t*t*(3-2*t);
        float a=flake(i), b=flake(i+float2(1,0));
        float c=flake(i+float2(0,1)), d=flake(i+1);
        float lo=lerp(a,b,t.x), hi=lerp(c,d,t.x);
        return float3(lerp(lo,hi,t.y),gradient*float2(lerp(b-a,d-c,t.y),hi-lo));
    }

    float field(float2 p) { return relief(p).x; }
}
