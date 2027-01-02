struct Scene {
    size: vec2f,       // of the area, in pixels
    time: f32,         // seconds
    work: f32,         // seconds the agent has spent working; use it to move faster then
    busy: f32,         // 0 to 1: the agent is working
    waiting: f32,      // 0 to 1: the agent needs the user
    finished: f32,     // 1 when the agent finishes, back to 0 within 3 seconds
    voice: f32,        // 0 to 1: how loud the user is talking
    effort: f32,       // 0 to 1: how hard the agent thinks. Low is 0.2, medium 0.4,
                       // high 0.6, xhigh 0.8 and max 1. Medium if unknown
    ground: vec4f,     // the theme's colours
    text: vec4f,
    colors: array<vec4f, 16>,
}
@group(0) @binding(0) var<uniform> scene: Scene;

/// Looks random from 0 to 1, but is always the same for the same place.
fn random(p: vec2f) -> f32 {
    // In whole numbers, as rounding would leave seams between neighbours.
    // Zero and minus zero are the same place.
    var v = bitcast<vec2u>(select(p, vec2f(0.0), p == vec2f(0.0)));
    for (var i = 0; i < 2; i++) {
        v = v * 1664525u + 1013904223u;
        v.x += v.y * 1664525u;
        v.y += v.x * 1664525u;
        v ^= v >> vec2u(16u);
    }
    return f32(v.x >> 8u) / 16777216.0;
}

/// Smooth hills from 0 to 1, about one to a unit.
fn noise(p: vec2f) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let s = f * f * (3.0 - 2.0 * f);
    let low = mix(random(i), random(i + vec2f(1.0, 0.0)), s.x);
    let high = mix(random(i + vec2f(0.0, 1.0)), random(i + vec2f(1.0, 1.0)), s.x);
    return mix(low, high, s.y);
}

/// Noise with finer and finer detail, like smoke.
fn clouds(p: vec2f) -> f32 {
    var q = p;
    var sum = 0.0;
    var part = 0.5;
    for (var i = 0; i < 5; i++) {
        sum += part * noise(q);
        q = mat2x2f(1.6, 1.2, -1.2, 1.6) * q + 7.3;
        part *= 0.5;
    }
    return sum;
}

/// Light to add: the edges glow while the agent needs the user, and a ring
/// spreads when it finishes.
fn alerts(pixel: vec2f) -> vec3f {
    if scene.waiting + scene.finished < 0.001 {
        return vec3f(0.0); // most of the time
    }
    let p = (pixel - 0.5 * scene.size) / scene.size.y;
    let edge = min(pixel, scene.size - pixel) / scene.size.y;
    let rim = exp(-min(edge.x, edge.y) * 22.0);
    let pulse = 0.6 + 0.4 * sin(scene.time * 2.5);
    let ring = (1.0 - scene.finished) * 1.6 - length(p);
    let wave = exp(-ring * ring * 250.0) * scene.finished;
    return scene.colors[3].rgb * rim * pulse * scene.waiting * 0.8
        + scene.colors[10].rgb * wave * 0.5;
}
