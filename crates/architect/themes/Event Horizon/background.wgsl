// A black hole bends the stars behind it. Its disk spins up while the agent works.

const HOLE = 0.17;

fn stars(p: vec2f) -> f32 {
    let cell = floor(p * 26.0);
    let spot = 0.2 + 0.6 * vec2f(random(cell + 3.1), random(cell + 8.7));
    let away = length(fract(p * 26.0) - spot);
    let here = step(0.72, random(cell));
    let twinkle = 0.7 + 0.3 * sin(scene.time * 1.3 + random(cell + 5.0) * 40.0);
    return here * twinkle * exp(-away * away * 260.0);
}

/// Hot gas going round: brighter close in, and on the side that comes closer.
fn gas(angle: f32, r: f32) -> vec3f {
    let spin = scene.time * 0.12 + scene.work * 0.5;
    // Two turned copies fade into each other, so it never winds up.
    let phase = fract(spin * 0.25);
    var sum = 0.0;
    for (var i = 0; i < 2; i++) {
        let part = fract(phase + f32(i) * 0.5);
        let turned = angle + part * 2.2 / (r / HOLE) - f32(i) * 2.0;
        let ring = vec2f(cos(turned), sin(turned)) * 1.6;
        let streaks = noise(ring + vec2f(r * 42.0, r * 9.0)) * 0.65 + noise(ring * 3.0 + r * 90.0) * 0.35;
        sum += streaks * (1.0 - abs(part * 2.0 - 1.0));
    }
    let heat = exp(-(r / HOLE - 1.3) * 1.25);
    let side = 1.0 - 0.55 * cos(angle);
    let color = mix(vec3f(0.95, 0.3, 0.08), vec3f(1.0, 0.86, 0.62), clamp(heat * 1.1, 0.0, 1.0));
    return color * sum * heat * side * (0.75 + 0.45 * scene.busy + 0.8 * scene.voice);
}

fn background(pixel: vec2f) -> vec3f {
    let wide = scene.size.x / scene.size.y;
    var p = (pixel - 0.5 * scene.size) / scene.size.y;
    // To the right, as most text is on the left.
    p -= vec2f(0.24 * wide, 0.04);
    let tilt = 0.22;
    p = mat2x2f(cos(tilt), sin(tilt), -sin(tilt), cos(tilt)) * p;
    let r = length(p);

    // Light that passes close by is bent.
    let bent = p * (1.0 - HOLE * HOLE * 1.6 / max(r * r, 0.0001));
    let outside = smoothstep(HOLE * 0.98, HOLE * 1.04, r);
    var light = vec3f(stars(bent) + 0.6 * stars(bent * 1.9 + 4.0)) * outside * 0.8;
    light += scene.colors[1].rgb * clouds(bent * 1.7) * 0.05 * outside;

    // The far side of the disk, lifted over and under the hole.
    let halo = smoothstep(HOLE * 1.02, HOLE * 1.2, r) * smoothstep(HOLE * 2.3, HOLE * 1.25, r);
    light += gas(atan2(p.y, p.x), r) * halo * 0.75;
    let edge = (r - HOLE * 1.05) / 0.004;
    light += vec3f(1.0, 0.85, 0.65) * exp(-edge * edge) * 0.7;

    // The near side passes in front.
    let flat_ = vec2f(p.x, p.y / 0.1);
    let d = length(flat_);
    let disk = smoothstep(HOLE * 1.15, HOLE * 1.5, d) * smoothstep(HOLE * 4.6, HOLE * 2.2, d);
    let front = select(outside, 1.0, p.y > 0.0);
    let glow = gas(atan2(flat_.y, flat_.x), d * 0.6 + HOLE * 0.45) * disk * front;
    light = light * (1.0 - 0.7 * disk * front) + glow * 1.1;
    light += vec3f(0.9, 0.4, 0.15) * exp(-r * 4.5) * 0.12 * outside;
    return scene.ground.rgb + light + alerts(pixel);
}
