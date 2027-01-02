// Koi swim in a dark pond, a little livelier while the agent works. Drops make
// rings on the water.

fn turned(p: vec2f, a: f32) -> vec2f {
    return vec2f(cos(a) * p.x + sin(a) * p.y, cos(a) * p.y - sin(a) * p.x);
}

/// Where a fish is at a time on its way around the pond.
fn way(i: f32, t: f32, wide: f32) -> vec2f {
    let a = t * (0.75 + 0.1 * i) + i * 2.4;
    return vec2f((0.20 + 0.055 * i) * wide * 2.0 * cos(a) + 0.07 * sin(a * 2.3 + i),
        (0.16 + 0.045 * i) * sin(a * (1.0 + 0.5 * f32(i32(i) % 2)) + i) + 0.04 * cos(a * 1.7));
}

/// A koi seen from above, swimming along x. a: how much of it is here.
fn koi(q: vec2f, i: f32) -> vec4f {
    if abs(q.x) > 0.13 || abs(q.y) > 0.06 { return vec4f(0.0); }
    let wag = sin(q.x * 26.0 + (scene.time * 2.2 + scene.work * 1.5) + i * 2.0);
    let y = q.y - 0.011 * wag * smoothstep(0.06, -0.10, q.x);
    let x = q.x;
    // Body, tail and fins.
    let nose = clamp((0.075 - x) / 0.03, 0.0, 1.0);
    let half = 0.0185 * sqrt(nose) * smoothstep(-0.085, 0.03, x) + 0.0015;
    let body = smoothstep(0.0015, -0.0015, abs(y) - half) * step(-0.08, x) * step(x, 0.075);
    let back = clamp((-0.06 - x) / 0.05, 0.0, 1.0);
    let fan = 0.021 * pow(back, 0.8);
    let notch = step(-0.112 + 0.022 * (1.0 - abs(y) / 0.021), x);
    let tail = smoothstep(0.002, -0.002, abs(y) - fan) * step(x, -0.06) * notch;
    let f = vec2f(x - 0.027, abs(y) - 0.019);
    let fin = smoothstep(1.0, 0.8, length(turned(f, 0.9) / vec2f(0.007, 0.018)));

    let cream = scene.colors[15].rgb * 0.75;
    let red = scene.colors[1].rgb * vec3f(0.95, 0.62, 0.45);
    var patch_ = smoothstep(0.50, 0.56, noise(vec2f(x * 34.0, y * 26.0) + i * 9.7));
    if i == 2.0 { patch_ = 1.0; }
    var color = mix(cream, red, patch_);
    if i == 3.0 { color = mix(scene.colors[3].rgb * 0.8, cream, patch_); }
    let dark = smoothstep(0.63, 0.66, noise(vec2f(x * 48.0, y * 40.0) + i * 5.1 + 30.0));
    color = mix(color, scene.colors[0].rgb, dark * step(0.5, fract(i * 0.5)) * 0.85);
    color *= 0.72 + 0.28 * smoothstep(half, 0.0, abs(y));
    let eye = smoothstep(0.0028, 0.0018, length(vec2f(x - 0.060, abs(y) - 0.0085)));
    color = mix(color, vec3f(0.02), eye);
    let thin = max(fin, tail) * (1.0 - body);
    return vec4f(mix(color, cream * 0.8, thin * 0.4), max(body, thin * 0.5));
}

fn background(pixel: vec2f) -> vec3f {
    let wide = 0.5 * scene.size.x / scene.size.y;
    let p = (pixel - 0.5 * scene.size) / scene.size.y;
    let t = scene.time;
    let water = scene.colors[6].rgb;

    // Rings from drops bend what is below.
    var bend = vec2f(0.0);
    var rings = 0.0;
    for (var i = 0; i < 4; i++) {
        let k = f32(i);
        let beat = t * (0.13 + 0.02 * k) + k * 0.37;
        let round = floor(beat);
        let age = fract(beat);
        let on = step(0.55 - 0.45 * scene.busy, random(vec2f(round, k + 20.0)));
        let at = (vec2f(random(vec2f(round, k)), random(vec2f(round, k + 9.0))) - 0.5) * vec2f(2.0 * wide, 1.0);
        let d = p - at;
        let r = length(d);
        let front = r - age * 0.36;
        let wave = sin(front * 130.0) * exp(-front * front * 900.0) * (1.0 - age) * smoothstep(0.0, 0.06, age) * on;
        bend += d / max(r, 0.01) * wave * 0.004;
        rings += wave;
    }
    let q = p + bend + (vec2f(noise(p * 5.0 + t * 0.2), noise(p * 5.0 + 9.0 - t * 0.2)) - 0.5) * 0.008;

    // Light on the floor of the pond, and a few stones.
    var light = water * (0.03 + 0.07 * clouds(q * 2.2 + 3.0));
    let web = abs(noise(q * 7.0 + t * 0.16) - noise(q * 7.0 + 23.0 - t * 0.14));
    light += water * exp(-web * 17.0) * (0.045 + 0.04 * scene.busy + 0.08 * scene.voice);

    let swim = t * 0.055 + scene.work * 0.045;
    for (var i = 0; i < 5; i++) {
        let k = f32(i);
        let at = way(k, swim, wide);
        let ahead = way(k, swim + 0.02, wide) - at;
        let a = atan2(ahead.y, ahead.x);
        let size = 1.25 - 0.1 * k;
        let shadow = koi(turned(q - at - vec2f(0.012, 0.022), a) / size, k).a;
        light *= 1.0 - 0.55 * shadow;
        let fish = koi(turned(q - at, a) / size, k);
        light = mix(light, fish.rgb * 0.62 + water * 0.03, fish.a * 0.92);
    }
    light += scene.colors[15].rgb * max(rings, 0.0) * 0.16;

    // Lily pads float along the sides, and one has a flower.
    for (var i = 0; i < 9; i++) {
        let k = f32(i);
        let one = random(vec2f(k, 51.0));
        let left = select(-1.0, 1.0, i % 2 == 0);
        let at = vec2f(left * wide * (0.66 + 0.36 * one), 0.47 - 0.118 * k + 0.05 * one)
            + 0.006 * vec2f(sin(t * 0.3 + k), cos(t * 0.25 + k * 2.0));
        let d = turned(p - at, k * 1.9 + 0.08 * sin(t * 0.2 + k));
        let r = 0.045 + 0.045 * random(vec2f(k, 52.0));
        let angle = atan2(d.y, d.x);
        let far = length(d);
        let edge = r * smoothstep(0.02, 0.24, abs(angle));
        light *= 1.0 - 0.4 * smoothstep(r * 1.12, r * 0.9, length(p - at - vec2f(0.010, 0.016)));
        let veins = smoothstep(0.10, 0.0, abs(fract(angle * 1.9) - 0.5)) * smoothstep(0.0, r, far);
        let leaf = scene.colors[2].rgb * (0.24 + 0.09 * far / r + 0.08 * veins) * vec3f(0.75, 1.0, 0.72);
        light = mix(light, leaf, smoothstep(0.002, -0.002, far - edge));
        if i == 2 || i == 5 {
            for (var j = 0; j < 2; j++) {
                let ring = f32(j);
                let petal = cos(angle * (4.0 - ring * 1.0)) * cos(angle * (4.0 - ring * 1.0));
                let size = (0.034 - 0.012 * ring) * (0.55 + 0.45 * petal);
                let pink = mix(scene.colors[5].rgb, scene.colors[15].rgb, 0.25 + 0.35 * ring + far * 7.0);
                light = mix(light, pink * (0.55 + 0.12 * ring), smoothstep(0.002, -0.002, far - size));
            }
            light = mix(light, scene.colors[3].rgb * 0.8, smoothstep(0.007, 0.005, far));
        }
    }
    return scene.ground.rgb + light + alerts(pixel) * 0.7;
}
