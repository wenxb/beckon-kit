struct DisplayColorParams {
    enabled: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
    lut: array<vec4<f32>, 513>,
}

@group(0) @binding(0) var scene: texture_2d<f32>;
@group(1) @binding(0) var<uniform> color_params: DisplayColorParams;

@vertex
fn vs_fullscreen(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

fn apply_display_trc(pixel: vec4<f32>) -> vec4<f32> {
    if (color_params.enabled == 0u || pixel.a <= 0.0) {
        return pixel;
    }
    var straight = pixel.rgb;
    if (pixel.a < 1.0) {
        straight = pixel.rgb / pixel.a;
    }
    let s = clamp(straight, vec3<f32>(0.0), vec3<f32>(1.0)) * 512.0;
    let i0 = min(u32(s.r), 511u);
    let i1 = min(u32(s.g), 511u);
    let i2 = min(u32(s.b), 511u);
    let mapped = vec3<f32>(
        mix(color_params.lut[i0].r, color_params.lut[i0 + 1u].r, s.r - f32(i0)),
        mix(color_params.lut[i1].g, color_params.lut[i1 + 1u].g, s.g - f32(i1)),
        mix(color_params.lut[i2].b, color_params.lut[i2 + 1u].b, s.b - f32(i2)),
    );
    return vec4<f32>(mapped * pixel.a, pixel.a);
}

@fragment
fn fs_present(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let pixel = textureLoad(scene, vec2<i32>(position.xy), 0);
    return apply_display_trc(pixel);
}
