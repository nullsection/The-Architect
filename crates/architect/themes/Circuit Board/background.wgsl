// Signals run along the tracks of a circuit board, more of them and faster
// while the agent works. The processor lights up with its effort.

/// Distance outside a box.
fn box(p: vec2f, half: vec2f) -> f32 {
    let d = abs(p) - half;
    return length(max(d, vec2f(0.0))) + min(max(d.x, d.y), 0.0);
}

/// Tracks that run along x and step sideways together at 45 degrees.
/// x: the copper, y: the signals.
fn tracks(p: vec2f, seed: f32) -> vec2f {
    let wave = abs(fract(p.x * 0.55 + seed * 0.37) * 2.0 - 1.0) / 1.1;
    let step_ = clamp(wave - 0.35, 0.0, 0.21);
    let y = (p.y - step_) / 0.03;
    let lane = floor(y) + seed * 57.0;
    let off = (fract(y) - 0.5) * 0.03;

    // Each lane is cut into pieces with a pad at both ends.
    let long = 0.55 + 0.9 * random(vec2f(lane, 2.0));
    let along = p.x / long + random(vec2f(lane, 7.0));
    let piece = vec2f(lane, floor(along));
    let here = step(0.45, random(piece + 11.0));
    let x = fract(along) * long;
    let end = min(x - 0.02, long - 0.02 - x);
    let line = smoothstep(0.0027, 0.0015, abs(off)) * step(0.008, end);
    let level = step(step_, 0.0) + step(0.21, step_);
    let pad = level * smoothstep(0.0022, 0.001, abs(length(vec2f(end, off)) - 0.0065));

    let one = random(piece + 23.0);
    let go = fract((scene.time * 0.10 + scene.work * 0.35) * (0.6 + one) + one * 9.0);
    let way = select(x, long - x, random(piece + 31.0) > 0.5);
    let behind = go * (long + 0.5) - way;
    let on = step(0.72 - 0.5 * scene.busy * (0.4 + 0.6 * scene.effort), random(piece + 41.0));
    let pulse = step(0.0, behind) * exp(-behind * 13.0) * on;
    let glow = exp(-abs(off) * 190.0) * step(0.0, end);
    return vec2f(max(line, pad), pulse * (line + 0.35 * glow)) * here;
}

fn background(pixel: vec2f) -> vec3f {
    let p = (pixel - 0.5 * scene.size) / scene.size.y;
    let power = scene.busy * (0.35 + 0.65 * scene.effort) + 0.5 * scene.voice;
    let green = scene.colors[2].rgb;
    let gold = scene.colors[3].rgb;
    var light = green * (0.015 + 0.02 * noise(p * 3.0));

    let half = vec2f(0.17);
    let edge = box(p, half);
    // Two layers: one across, and one from top to bottom, fainter.
    let near = tracks(p, 1.0);
    let far = tracks(p.yx + 3.0, 2.0);
    light += green * (near.x * 0.17 + far.x * 0.07);
    light += mix(green, vec3f(1.0), 0.35) * (near.y * 0.8 + far.y * 0.35);

    // The processor: pins, body, die, and a grid that flickers as it thinks.
    if edge < 0.05 {
        let side = select(p.yx, p.xy, abs(p.x) > abs(p.y));
        let pin = abs(fract(side.y / 0.02) - 0.5) * 0.02;
        let pins = smoothstep(0.0055, 0.004, pin) * step(edge, 0.03) * step(abs(side.y), 0.16);
        light = mix(light, gold * (0.28 + 0.25 * power), pins);
        light = mix(light, scene.ground.rgb * 1.5, step(edge, 0.008));
        light += green * exp(-abs(edge - 0.008) * 500.0) * 0.35;
        let die = box(p, vec2f(0.1));
        let cell = floor(p / 0.0125);
        let gate = box(fract(p / 0.0125) - 0.5, vec2f(0.34));
        let beat = floor(scene.time * (1.0 + random(cell)) + random(cell + 4.0) * 20.0);
        let lit = step(0.86 - 0.5 * power, random(cell + beat * 1.7));
        light += mix(green, gold, step(0.8, random(cell + 9.0))) * step(die, 0.0) * step(gate, 0.0)
            * (0.07 + lit * (0.16 + 0.4 * power));
        light += gold * exp(-abs(die - 0.006) * 600.0) * 0.4;
        // The mark for pin 1.
        light += gold * smoothstep(0.006, 0.004, length(p + 0.145)) * 0.5;
    }
    light += green * exp(-max(edge, 0.0) * 9.0) * 0.13 * power;
    return scene.ground.rgb + light + alerts(pixel);
}
