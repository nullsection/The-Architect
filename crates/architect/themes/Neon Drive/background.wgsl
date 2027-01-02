// A road at night towards a sun that never sets. You drive faster while the
// agent works.

fn hills(x: f32) -> f32 {
    let far = 1.0 - exp(-abs(x) * 3.0);
    return (0.02 + 0.17 * noise(vec2f(x * 5.0, 3.0)) + 0.05 * noise(vec2f(x * 17.0, 8.0))) * far;
}

fn background(pixel: vec2f) -> vec3f {
    let p = (pixel - vec2f(0.5 * scene.size.x, 0.56 * scene.size.y)) / scene.size.y;
    let power = scene.busy * (0.35 + 0.65 * scene.effort) + 0.5 * scene.voice;
    let pink = scene.colors[5].rgb;
    let cyan = scene.colors[6].rgb;
    let gold = scene.colors[3].rgb;
    var light = vec3f(0.0);

    if p.y < 0.0 {
        let up = -p.y;
        light = mix(pink, scene.colors[4].rgb, smoothstep(0.0, 0.5, up)) * exp(-up * 4.5) * (0.2 + 0.12 * power);
        let cell = floor(p * 60.0);
        let star = length(fract(p * 60.0) - 0.3 - 0.4 * vec2f(random(cell), random(cell + 3.0)));
        let twinkle = 0.5 + 0.5 * sin(scene.time + random(cell + 6.0) * 40.0);
        light += vec3f(0.9, 0.85, 1.0) * smoothstep(0.14, 0.0, star) * step(0.96, random(cell + 9.0)) * twinkle * 0.7;

        // The sun, cut into bars that sink.
        let s = p + vec2f(0.0, 0.17);
        let r = length(s);
        let height = clamp((0.21 - s.y) / 0.42, 0.0, 1.0);
        let gap = 0.5 * (1.0 - smoothstep(0.0, 0.62, height));
        let bar = smoothstep(gap - 0.03, gap + 0.03, abs(fract(s.y * 26.0 - scene.time * 0.12) - 0.5) + 0.001);
        let sun = mix(pink, gold, height) * (0.42 + 0.15 * power);
        light = mix(light, sun, smoothstep(0.211, 0.208, r) * bar);
        light += pink * exp(-max(r - 0.2, 0.0) * 9.0) * (0.10 + 0.12 * power);

        // Hills in front of it, with a lit edge.
        let top = hills(p.x);
        light = mix(light, scene.ground.rgb * 0.5, smoothstep(0.0, 0.003, top - up));
        light += cyan * exp(-abs(top - up) * 330.0) * 0.4 * smoothstep(0.05, 0.3, abs(p.x));
    } else {
        // The ground as a grid in perspective.
        let depth = 0.16 / (p.y + 0.004);
        let travel = scene.time * 0.2 + scene.work * 0.4;
        let g = vec2f(p.x * depth * 2.2, depth + travel);
        // Lines are as wide as a pixel needs at that distance.
        let thin = vec2f(depth * 2.2, depth * depth / 0.16) / scene.size.y;
        let d = 0.5 - abs(fract(g) - 0.5);
        let soft = smoothstep(vec2f(0.0), vec2f(1.0), vec2f(0.5) / max(thin, vec2f(0.001)) * 0.25);
        let line = exp(-d / (thin * 1.5 + 0.008)) * soft;
        let fade = smoothstep(0.0, 0.10, p.y);
        light = mix(pink, cyan, smoothstep(0.0, 0.4, p.y)) * (line.x + line.y) * (0.2 + 0.28 * power) * fade;
        light += pink * exp(-p.y * 16.0) * (0.22 + 0.15 * power);

        // The road, its middle line, and the sun on it.
        let road = smoothstep(0.02, 0.0, abs(p.x) - 0.03 - 0.5 * p.y);
        light = mix(light, scene.ground.rgb * 0.35 + pink * exp(-p.y * 9.0) * 0.12, road);
        let side = abs(abs(p.x) - 0.03 - 0.5 * p.y);
        light += cyan * exp(-side * 230.0 / (1.0 + 5.0 * p.y)) * (0.35 + 0.3 * power);
        let dash = step(0.5, fract(depth * 1.5 + travel * 1.5)) * smoothstep(0.02, 0.08, p.y);
        light += gold * smoothstep(0.018, 0.010, abs(p.x) / (p.y + 0.06)) * dash * 0.5;
    }
    return scene.ground.rgb + light + alerts(pixel);
}
