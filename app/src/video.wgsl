// Video rendering for DezKVM Desktop.
//
// Pass 1 (only for YUV sources): convert the packed/planar YUV texture to an
// RGBA texture at the frame's native size using exact texel loads.
// Pass 2: draw the RGBA texture into the window rectangle with filtering,
// colour adjustments and letterboxing (clipped by the scissor rect).

struct Conv {
    format: u32,   // 1 = YUYV, 2 = UYVY, 3 = NV12
    bt709: u32,
    width: u32,
    height: u32,
};

@group(0) @binding(0) var<uniform> conv: Conv;
@group(0) @binding(1) var src0: texture_2d<f32>;
@group(0) @binding(2) var src1: texture_2d<f32>;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> VsOut {
    // Fullscreen triangle.
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    var o: VsOut;
    o.pos = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    o.uv = vec2<f32>(x, y);
    return o;
}

fn yuv_to_rgb(y: f32, u: f32, v: f32, bt709: u32) -> vec3<f32> {
    // Limited range (16..235 / 16..240).
    let c = (y - 16.0 / 255.0) * (255.0 / 219.0);
    let d = (u - 0.5) * (255.0 / 224.0);
    let e = (v - 0.5) * (255.0 / 224.0);
    var rgb: vec3<f32>;
    if (bt709 == 1u) {
        rgb = vec3<f32>(c + 1.5748 * e, c - 0.1873 * d - 0.4681 * e, c + 1.8556 * d);
    } else {
        rgb = vec3<f32>(c + 1.402 * e, c - 0.344136 * d - 0.714136 * e, c + 1.772 * d);
    }
    return clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_convert(in: VsOut) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.pos.xy);
    var rgb: vec3<f32>;
    if (conv.format == 3u) {
        let y = textureLoad(src0, px, 0).r;
        let uv = textureLoad(src1, px / 2, 0).rg;
        rgb = yuv_to_rgb(y, uv.r, uv.g, conv.bt709);
    } else {
        let t = textureLoad(src0, vec2<i32>(px.x / 2, px.y), 0);
        let odd = (px.x & 1) == 1;
        if (conv.format == 1u) {
            // Y0 U Y1 V
            let y = select(t.r, t.b, odd);
            rgb = yuv_to_rgb(y, t.g, t.a, conv.bt709);
        } else {
            // U Y0 V Y1
            let y = select(t.g, t.a, odd);
            rgb = yuv_to_rgb(y, t.r, t.b, conv.bt709);
        }
    }
    return vec4<f32>(rgb, 1.0);
}

struct Disp {
    rect: vec4<f32>,     // NDC x0, y0, x1, y1
    adjust: vec4<f32>,   // brightness, contrast, saturation, gamma
};

@group(0) @binding(0) var<uniform> disp: Disp;
@group(0) @binding(1) var image: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

@vertex
fn vs_quad(@builtin(vertex_index) i: u32) -> VsOut {
    let corner = vec2<f32>(f32(i & 1u), f32((i >> 1u) & 1u));
    var o: VsOut;
    let x = mix(disp.rect.x, disp.rect.z, corner.x);
    let y = mix(disp.rect.y, disp.rect.w, corner.y);
    o.pos = vec4<f32>(x, y, 0.0, 1.0);
    o.uv = corner;
    return o;
}

@fragment
fn fs_display(in: VsOut) -> @location(0) vec4<f32> {
    var c = textureSample(image, samp, in.uv).rgb;
    let a = disp.adjust;
    if (a.x != 0.0 || a.y != 1.0 || a.z != 1.0 || a.w != 1.0) {
        c = (c - 0.5) * a.y + 0.5 + a.x;
        let l = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
        c = mix(vec3<f32>(l), c, a.z);
        c = pow(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / a.w));
    }
    return vec4<f32>(c, 1.0);
}
