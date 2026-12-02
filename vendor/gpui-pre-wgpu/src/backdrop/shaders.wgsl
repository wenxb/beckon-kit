struct Params {
    viewport: vec2<f32>,
    origin: vec2<f32>,
    extent: vec2<f32>,
    samples: vec2<f32>,
    bounds: vec4<f32>,
    clip: vec4<f32>,
    corners: vec4<f32>,
    effect: vec4<f32>, // sigma, opacity, sRGB target, saturation
    feather: vec4<f32>, // edge feather sigma in physical pixels, reserved x3
    mask_rect: vec4<f32>, // optional atlas mask tile rect (x, y, w, h); w == 0 disables mask
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var snapshot: texture_2d<f32>;
@group(0) @binding(3) var mask_tex: texture_2d<f32>;

@vertex
fn vs_fullscreen(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

fn linear_pixel(coordinate: vec2<i32>) -> vec4<f32> {
    // Filter directly in display sRGB space (matching W3C CSS / Skia `backdrop-filter: blur()`)
    // so light-theme dark silhouettes stay legible and dark-theme highlights do not blow out.
    return textureLoad(source, clamp(coordinate, vec2<i32>(0), vec2<i32>(params.extent) - 1), 0);
}

@fragment
fn fs_downsample(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let step = params.extent / params.samples;
    let start = floor(position.xy) * step;
    let end = start + step;
    let lower = vec2<i32>(floor(start));
    let upper = vec2<i32>(ceil(end));
    var result = vec4<f32>(0.0);
    // Average every covered source pixel. A fixed sparse tap pattern aliases
    // stripes and text when a large sigma or fractional DPI changes this step.
    for (var y = lower.y; y < upper.y; y += 1) {
        for (var x = lower.x; x < upper.x; x += 1) {
            let pixel = vec2<f32>(f32(x), f32(y));
            let weight = min(end, pixel + 1.0) - max(start, pixel);
            result += linear_pixel(vec2<i32>(x, y)) * weight.x * weight.y;
        }
    }
    return result / (step.x * step.y);
}

fn work_pixel(coordinate: vec2<i32>) -> vec4<f32> {
    return textureLoad(source, clamp(coordinate, vec2<i32>(0), vec2<i32>(params.samples) - 1), 0);
}

fn gaussian(position: vec2<f32>, axis: vec2<i32>, step: f32) -> vec4<f32> {
    let sigma = max(params.effect.x / step, 0.001);
    let radius = i32(min(ceil(sigma * 3.0), 24.0));
    var total = 0.0;
    var result = vec4<f32>(0.0);
    for (var index = -radius; index <= radius; index += 1) {
        let distance = f32(index) / sigma;
        let weight = exp(-0.5 * distance * distance);
        result += work_pixel(vec2<i32>(position) + axis * index) * weight;
        total += weight;
    }
    return result / total;
}

@fragment
fn fs_horizontal(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return gaussian(position.xy, vec2<i32>(1, 0), params.extent.x / params.samples.x);
}

@fragment
fn fs_vertical(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return gaussian(position.xy, vec2<i32>(0, 1), params.extent.y / params.samples.y);
}

fn filtered(position: vec2<f32>) -> vec4<f32> {
    let coordinate = (position - params.origin) * params.samples / params.extent - 0.5;
    let base = vec2<i32>(floor(coordinate));
    let fraction = fract(coordinate);
    let upper = mix(work_pixel(base), work_pixel(base + vec2<i32>(1, 0)), fraction.x);
    let lower = mix(work_pixel(base + vec2<i32>(0, 1)), work_pixel(base + vec2<i32>(1, 1)), fraction.x);
    return mix(upper, lower, fraction.y);
}

fn gaussian_cdf(z: f32) -> f32 {
    // High-accuracy approximation of standard normal CDF Phi(z) matching SVG <feGaussianBlur>.
    let s = clamp(z, -6.0, 6.0);
    let k = 0.7978845608 * (s + 0.044715 * s * s * s);
    return 0.5 * (1.0 + tanh(k));
}

fn coverage(position: vec2<f32>) -> f32 {
    let center = params.bounds.xy + params.bounds.zw * 0.5;
    let right = position.x > center.x;
    let bottom = position.y > center.y;
    let top_radius = select(params.corners.x, params.corners.y, right);
    let bottom_radius = select(params.corners.w, params.corners.z, right);
    let radius = select(top_radius, bottom_radius, bottom);
    let inset = abs(position - center) - params.bounds.zw * 0.5 + radius;
    let distance = length(max(inset, vec2<f32>(0.0))) + min(max(inset.x, inset.y), 0.0) - radius;
    let feather = params.feather.x;
    if (feather > 0.0) {
        return gaussian_cdf(-distance / feather);
    }
    return clamp(0.5 - distance, 0.0, 1.0);
}

fn mask_coverage(position: vec2<f32>) -> f32 {
    if (params.mask_rect.z <= 0.0 || params.mask_rect.w <= 0.0) {
        return 1.0;
    }
    let uv = (position - params.bounds.xy) / max(params.bounds.zw, vec2<f32>(1.0));
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) {
        return 0.0;
    }
    let coord = params.mask_rect.xy + uv * params.mask_rect.zw - 0.5;
    let lo = vec2<i32>(params.mask_rect.xy);
    let hi = vec2<i32>(params.mask_rect.xy + params.mask_rect.zw) - vec2<i32>(1);
    let base = vec2<i32>(floor(coord));
    let frac = fract(coord);
    let a00 = textureLoad(mask_tex, clamp(base, lo, hi), 0).a;
    let a10 = textureLoad(mask_tex, clamp(base + vec2<i32>(1, 0), lo, hi), 0).a;
    let a01 = textureLoad(mask_tex, clamp(base + vec2<i32>(0, 1), lo, hi), 0).a;
    let a11 = textureLoad(mask_tex, clamp(base + vec2<i32>(1, 1), lo, hi), 0).a;
    return mix(mix(a00, a10, frac.x), mix(a01, a11, frac.x), frac.y);
}

@fragment
fn fs_composite(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    if (any(position.xy < params.clip.xy) || any(position.xy >= params.clip.zw)) {
        discard;
    }
    let amount = coverage(position.xy) * mask_coverage(position.xy) * fast_clip_coverage(position.xy) * params.effect.y;
    if (amount == 0.0) {
        discard;
    }
    let original = textureLoad(snapshot, vec2<i32>(position.xy - params.origin), 0);
    var blurred = filtered(position.xy);
    let straight = blurred.rgb / max(blurred.a, 0.00001);
    var final_rgb = straight;
    if (params.effect.w != 1.0) {
        let luma = dot(final_rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        final_rgb = clamp(mix(vec3<f32>(luma), final_rgb, params.effect.w), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    if (original.a >= 0.999) {
        // Keep opaque window pixels at full alpha so sampling across transparent CSD margins
        // cannot punch holes or leak desktop windows behind frosted panels.
        let resolved_rgb = select(original.rgb, final_rgb, blurred.a > 0.001);
        return vec4<f32>(mix(original.rgb, resolved_rgb, amount), original.a);
    }
    if (params.effect.w != 1.0) {
        blurred = vec4<f32>(final_rgb * blurred.a, blurred.a);
    }
    return mix(original, blurred, amount);
}
