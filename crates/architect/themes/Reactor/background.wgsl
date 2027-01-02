// Looking down into a reactor pool. The core glows brighter the harder the
// agent works, and a red lamp turns when it needs you.

fn background(pixel: vec2f) -> vec3f {
    let p = (pixel - 0.5 * scene.size) / scene.size.y;
    let t = scene.time * 0.25 + scene.work * 0.35;
    let power = scene.busy * (0.35 + 0.65 * scene.effort) + 0.5 * scene.voice;
    let blue = mix(scene.colors[4].rgb, scene.colors[6].rgb, 0.35 + 0.4 * power);

    // The water bends what is below it.
    let bend = vec2f(noise(p * 7.0 + t), noise(p * 7.0 + 31.0 - t)) - 0.5;
    let q = p + bend * 0.014;
    let r = length(q);

    // Fuel rods stand in a grid, cut off in a circle.
    let size = 0.052;
    let id = round(q / size);
    let d = length(q - id * size) / size;
    let inside = step(length(id * size), 0.37);
    // A few are control rods, which stay dark.
    let control = step(0.9, random(id + 3.0));
    let beat = 0.75 + 0.25 * sin(scene.time * (0.6 + random(id)) + random(id + 8.0) * 40.0);
    let rod = smoothstep(0.36, 0.28, d);
    let gap = exp(-abs(d - 0.42) * 9.0);
    let hot = exp(-r * r * 7.0) * (0.22 + 0.75 * power);
    var light = blue * inside * gap * hot * beat * (1.0 - 0.7 * control);
    light += mix(blue * 0.35, vec3f(0.75, 0.95, 1.0), 0.25 * power) * inside * rod * hot * (1.0 - control) * 0.55;

    // The glow in the water around it, and the steel ring that holds it.
    light += blue * exp(-max(r - 0.3, 0.0) * 5.5) * (0.07 + 0.2 * power);
    light += scene.colors[7].rgb * exp(-abs(r - 0.415) * 260.0) * (0.10 + 0.25 * power);
    let bolts = abs(fract(atan2(q.y, q.x) / 6.28319 * 24.0) - 0.5) / 24.0 * 6.28319 * r;
    light += blue * smoothstep(0.006, 0.003, length(vec2f(bolts, r - 0.44))) * 0.4;

    // Ripples of light, and bubbles that drift out from the core.
    let web = abs(noise(p * 9.0 + vec2f(t, -t)) - noise(p * 9.0 + 17.0 - t));
    light += blue * exp(-web * 22.0) * (0.03 + 0.05 * power);
    let out_ = vec2f(atan2(p.y, p.x) * 9.5493, r * 7.0 - t * 0.9);
    let cell = floor(out_);
    let spot = (fract(out_) - 0.25 - 0.5 * random(cell + 5.0)) * vec2f(r * 0.10472, 0.14286);
    let bubble = smoothstep(0.0035, 0.002, abs(length(spot) - 0.004));
    light += blue * bubble * step(0.8, random(cell)) * smoothstep(0.1, 0.3, r) * (0.15 + 0.5 * power);

    // The warning lamp.
    let sweep = pow(0.5 + 0.5 * cos(atan2(p.y, p.x) - scene.time * 3.0), 10.0);
    light = mix(light, light * vec3f(1.0, 0.35, 0.3), 0.8 * scene.waiting);
    light += scene.colors[1].rgb * sweep * smoothstep(0.1, 0.9, r) * 0.45 * scene.waiting;
    return scene.ground.rgb + light + alerts(pixel);
}
