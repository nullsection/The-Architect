// A fire among the pines. It burns higher while the agent works, and throws
// up sparks when it finishes.

/// How high a line of pines stands at this place.
fn pines(x: f32, size: f32, seed: f32) -> f32 {
    var top = 0.0;
    for (var i = -1; i <= 1; i++) {
        let id = floor(x / size) + f32(i);
        let one = random(vec2f(id, seed));
        let middle = (id + 0.5 + 0.5 * (one - 0.5)) * size;
        let tall = size * (1.5 + 1.9 * random(vec2f(id, seed + 5.0)));
        let half = tall * 0.21;
        // Branches in steps, wider further down.
        let out_ = abs(x - middle) / half;
        let level = 1.0 - out_;
        let jag = 0.10 * (fract(level * 7.0) - 0.5) * smoothstep(0.0, 0.3, out_);
        top = max(top, tall * clamp(level + jag, 0.0, 1.0));
    }
    return top;
}

fn to_line(p: vec2f, a: vec2f, b: vec2f) -> f32 {
    let along = clamp(dot(p - a, b - a) / dot(b - a, b - a), 0.0, 1.0);
    return length(p - a - (b - a) * along);
}

fn background(pixel: vec2f) -> vec3f {
    let p = (pixel - 0.5 * scene.size) / scene.size.y;
    let wide = 0.5 * scene.size.x / scene.size.y;
    let power = scene.busy * (0.4 + 0.6 * scene.effort) + 0.4 * scene.voice;
    let t = scene.time;
    let ember = scene.colors[1].rgb;
    let gold = scene.colors[3].rgb;
    let night = scene.colors[4].rgb;
    let floor_ = 0.33 + 0.012 * noise(vec2f(p.x * 4.0, 2.0));

    // Sky, stars, and a moon with a halo.
    var light = night * (0.03 + 0.10 * smoothstep(-0.5, 0.3, p.y));
    let q = p * 42.0;
    let id = floor(q);
    let star = length(fract(q) - 0.25 - 0.5 * vec2f(random(id), random(id + 3.0)));
    let twinkle = 0.6 + 0.4 * sin(t * 0.8 + random(id + 6.0) * 40.0);
    light += vec3f(0.95, 0.93, 0.85) * smoothstep(0.10, 0.0, star) * step(0.90, random(id + 9.0)) * twinkle * 0.6;
    let moon = p - vec2f(0.62 * wide, -0.27);
    let m = length(moon);
    let face = 0.8 + 0.2 * noise(moon * 45.0);
    light = mix(light, vec3f(0.80, 0.80, 0.74) * face * 0.6, smoothstep(0.045, 0.043, m));
    light += night * exp(-max(m - 0.043, 0.0) * 11.0) * 0.18;
    light += night * 0.05 * smoothstep(0.35, 0.8, clouds(p * vec2f(1.2, 3.0) + vec2f(t * 0.01, 1.0)));

    // The fire lights what is around it.
    let fire = vec2f(0.0, 0.385);
    let flicker = 0.85 + 0.15 * noise(vec2f(t * 2.2, 1.0));
    let warm = mix(ember, gold, 0.45) * (0.45 + 0.55 * power) * flicker;
    let reach = length((p - fire) * vec2f(0.75, 1.0));

    let far = pines(p.x, 0.085, 1.0);
    light = mix(light, night * 0.055, smoothstep(0.0, 0.004, far - (0.30 - p.y)));
    let near = pines(p.x + 0.03, 0.15, 2.0) * (0.45 + 0.75 * smoothstep(0.15, 0.6, abs(p.x)));
    let trees = smoothstep(0.0, 0.003, near - (floor_ - p.y));
    light = mix(light, scene.ground.rgb * 0.35 + warm * exp(-reach * 4.5) * 0.28, trees);

    // The ground.
    let soil = smoothstep(0.0, 0.004, p.y - floor_);
    let grain = 0.7 + 0.3 * noise(p * vec2f(60.0, 140.0));
    light = mix(light, scene.ground.rgb * 0.45 + warm * exp(-reach * 3.8) * 0.42 * grain, soil);

    // A tent, with a lamp on inside while there is work.
    let a = p - vec2f(0.46 * wide, 0.375);
    let side = abs(a.x + 0.015) * 0.95 - (a.y + 0.13) * 0.72;
    let tent = smoothstep(0.003, 0.0, max(side, a.y));
    let lamp = (0.10 + 0.45 * scene.busy) * (1.0 - 2.5 * length(a + vec2f(0.0, 0.03)));
    let seam = smoothstep(0.0015, 0.0005, abs(a.x + 0.015 + 0.10 * (a.y + 0.13)));
    light = mix(light, mix(scene.colors[2].rgb, gold, 0.55) * max(lamp, 0.04) * (1.0 - 0.5 * seam), tent);

    // Logs, and stones around them.
    let logs = min(to_line(p, fire + vec2f(-0.055, 0.016), fire + vec2f(0.045, -0.004)),
        to_line(p, fire + vec2f(0.055, 0.016), fire + vec2f(-0.045, -0.004)));
    light = mix(light, vec3f(0.16, 0.08, 0.05) + ember * 0.25 * noise(p * 130.0 + t * 0.4), smoothstep(0.011, 0.008, logs));

    // Flames.
    let up = fire.y + 0.012 - p.y;
    let tall = 0.10 + 0.085 * power;
    if up > -0.01 && up < 0.34 {
        let sway = (noise(vec2f(up * 9.0 - t * 1.3, 3.0)) - 0.5) * 0.09 * up / tall;
        let x = (p.x + sway) / (0.042 + 0.014 * power);
        let lick = noise(vec2f(x * 1.9, up * 17.0 - t * 3.2)) * 0.65 + noise(vec2f(x * 4.0, up * 34.0 - t * 5.0)) * 0.35;
        let heat = (1.0 - x * x) * 1.05 - up / tall + (lick - 0.5) * 0.95;
        var flame = mix(ember * 0.85, gold, smoothstep(0.10, 0.55, heat));
        flame = mix(flame, vec3f(1.0, 0.93, 0.74), smoothstep(0.6, 1.15, heat));
        light = mix(light, flame * 0.9, smoothstep(0.0, 0.22, heat) * smoothstep(-0.01, 0.006, up));
    }
    light += warm * exp(-reach * 7.5) * 0.30;

    // Sparks rise and fade.
    let many = 0.10 + 0.25 * power + 0.55 * scene.finished;
    for (var i = 0; i < 2; i++) {
        let k = f32(i);
        let h = fire.y - p.y;
        let bend = 0.05 * sin(h * 8.0 + t * 0.5 + k * 2.0) * h;
        let g = vec2f((p.x + bend) / (0.3 + h), h - t * (0.07 + 0.03 * k)) * vec2f(26.0, 15.0);
        let cell = floor(g) + k * 50.0;
        let d = length((fract(g) - 0.2 - 0.6 * vec2f(random(cell), random(cell + 2.0))) * vec2f(0.55 + h, 1.0));
        let glow = smoothstep(0.075, 0.0, d) * step(1.0 - many, random(cell + 4.0));
        light += mix(gold, ember, h * 1.8) * glow * smoothstep(0.05, 0.1, h) * exp(-h * 2.6) * exp(-pow(p.x * 3.0 / (0.25 + h), 2.0));
    }
    return scene.ground.rgb * 0.6 + light + alerts(pixel) * 0.7;
}
