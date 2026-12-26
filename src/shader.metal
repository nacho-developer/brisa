#include <metal_stdlib>
using namespace metal;

struct Inst {
    packed_float4 rect;
    packed_ushort4 uv;
    packed_uchar4 color;
    uint params; // tipo | radio << 8 | borde << 16
};
struct V {
    float4 pos [[position]];
    float2 local;
    float2 uv;
    float2 size [[flat]];
    float4 color [[flat]];
    uint params [[flat]];
};

vertex V vs(uint vid [[vertex_id]], uint iid [[instance_id]],
            const device Inst* insts [[buffer(0)]], constant float2& view [[buffer(1)]]) {
    Inst i = insts[iid];
    float2 c = float2(vid & 1, vid >> 1);
    float2 p = float2(i.rect[0], i.rect[1]) + c * float2(i.rect[2], i.rect[3]);
    V o;
    o.pos = float4(p.x / view.x * 2 - 1, 1 - p.y / view.y * 2, 0, 1);
    o.size = float2(i.rect[2], i.rect[3]);
    o.local = c * o.size;
    o.uv = float2(i.uv[0], i.uv[1]) + c * float2(i.uv[2], i.uv[3]);
    o.color = float4(i.color[0], i.color[1], i.color[2], i.color[3]) / 255.0;
    o.params = i.params;
    return o;
}

fragment float4 fs(V in [[stage_in]], texture2d<float> mask [[texture(0)]],
                   texture2d<float> emoji [[texture(1)]]) {
    constexpr sampler s(coord::pixel, filter::nearest);
    uint kind = in.params & 0xff;
    if (kind == 2) return emoji.sample(s, in.uv) * in.color.a;
    float a = in.color.a;
    if (kind == 1) {
        a *= mask.sample(s, in.uv).r;
    } else {
        float r = float((in.params >> 8) & 0xff);
        float b = float((in.params >> 16) & 0xff);
        if (r > 0 || b > 0) {
            float2 q = abs(in.local - in.size / 2) - in.size / 2 + r;
            float d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
            float cov = saturate(0.5 - d);
            if (b > 0) cov -= saturate(0.5 - (d + b));
            a *= cov;
        }
    }
    return float4(in.color.rgb * a, a);
}
