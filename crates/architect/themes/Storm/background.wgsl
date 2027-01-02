// A quiet night behind a window: rain on the glass and blurred city lights.
// It rains a little more while the agent works. When it finishes, lightning
// glows far away.

/// What is outside, out of focus.
fn outside(p: vec2f, flash: f32) -> vec3f {
    let cloud = clouds(p * vec2f(1.3, 2.4) + vec2f(scene.time * 0.008, 4.0));
    let cool = scene.colors[4].rgb;
    var light = cool * (0.03 + 0.10 * cloud) * smoothstep(0.55, -0.4, p.y);
    light += scene.colors[3].rgb * exp(-pow((p.y - 0.30) * 4.5, 2.0)) * 0.10;
    light += mix(cool, scene.colors[5].rgb, 0.4) * flash * (0.10 + 0.5 * cloud) * smoothstep(0.35, -0.5, p.y);

    // Street lamps and windows, as soft discs.
    for (var i = 0; i < 3; i++) {
        let k = f32(i);
        let size = 0.17 - 0.04 * k;
        let q = p / size + vec2f(k * 7.3, k * 3.1);
        let id = floor(q);
        let one = random(id + k * 19.0);
        let two = random(id + 41.0);
        let r = 0.14 + 0.16 * two;
        let middle = vec2f(r) + (1.0 - 2.0 * r) * vec2f(random(id + 5.0), random(id + 9.0));
        let d = length(fract(q) - middle);
        let row = (id.y + 0.5 - k * 3.1) * size;
        let here = step(0.45, one) * smoothstep(-0.05, 0.16, row) * smoothstep(0.52, 0.36, row);
        let breathe = 0.8 + 0.2 * sin(scene.time * (0.2 + 0.3 * two) + one * 40.0);
        var color = mix(scene.colors[3].rgb, scene.colors[1].rgb, step(0.72, two));
        color = mix(color, scene.colors[6].rgb, step(0.84, random(id + 77.0)));
        let disc = smoothstep(r, r * 0.72, d) * (0.75 + 0.25 * smoothstep(r * 0.4, r * 0.9, d));
        light += color * disc * here * breathe * (0.36 + 0.08 * k);
    }
    return light;
}

/// One size of drops that rest on the glass, come and go. xy: how they bend
/// what is behind, z: the edge of the drop.
fn resting(p: vec2f, size: f32, much: f32) -> vec3f {
    // Every row is shifted, or the drops would stand in lines.
    var q = p / size;
    q.x += 9.0 * random(vec2f(floor(q.y), size));
    let id = floor(q);
    let one = random(id + size * 900.0);
    let age = fract(scene.time * (0.02 + 0.03 * one) + one * 7.0);
    let r = (0.07 + 0.25 * pow(random(id + 3.0), 2.0)) * smoothstep(0.0, 0.15, age) * smoothstep(1.0, 0.8, age)
        * step(1.0 - much, random(id + 8.0));
    let middle = 0.30 + 0.40 * vec2f(random(id + 1.0), random(id + 2.0));
    let d = (fract(q) - middle) * vec2f(1.0, 0.86);
    let inside = smoothstep(r, r * 0.8, length(d));
    return vec3f(d / max(r, 0.01) * inside, inside);
}

/// Drops that run down, each in its own column, and the track they leave.
fn running(p: vec2f, size: f32, seed: f32) -> vec3f {
    let column = floor(p.x / size);
    let one = random(vec2f(column, seed));
    // It rests, then slides on.
    let t = scene.time * (0.035 + 0.03 * one) + scene.work * 0.02 + one * 13.0;
    let round = floor(t);
    let slide = fract(t) + 0.045 * sin(fract(t) * 37.0 + one * 9.0);
    let y = -0.6 + 1.25 * slide;
    let sway = 0.22 * sin(p.y * 9.0 + one * 30.0 + round) + 0.10 * sin(p.y * 23.0 + round);
    let x = (fract(p.x / size) - 0.5 - 0.6 * sway) * size;
    let here = step(0.45, random(vec2f(column + round * 17.0, seed + 4.0)));
    let r = 0.0085 + 0.004 * one;
    let d = vec2f(x, (p.y - y) * 0.72);
    let head = smoothstep(r, r * 0.75, length(d));
    let above = y - p.y;
    let track = smoothstep(r * 0.55, r * 0.3, abs(x)) * smoothstep(0.0, 0.02, above) * smoothstep(0.5, 0.05, above);
    return vec3f(d / r * head + vec2f(x / r, 0.0) * track * 0.5, max(head, track * 0.35)) * here;
}

fn background(pixel: vec2f) -> vec3f {
    let p = (pixel - 0.5 * scene.size) / scene.size.y;
    let more = scene.busy * (0.4 + 0.6 * scene.effort);

    // Far lightning swells and fades, it never flickers. Now and then there is
    // some without a reason.
    let round = floor(scene.time / 50.0);
    let since = (scene.time - round * 50.0 - 30.0 * random(vec2f(round, 2.0))) / 2.5;
    let far = smoothstep(0.0, 0.3, since) * smoothstep(1.0, 0.3, since) * 0.35;
    let flash = max(far, smoothstep(0.0, 0.6, scene.finished) * smoothstep(1.0, 0.85, scene.finished) * 0.8);

    let a = resting(p, 0.066, 0.30 + 0.25 * more);
    let b = resting(p + 7.7, 0.027, 0.28 + 0.27 * more);
    let c = running(p, 0.085, 1.0);
    let d = running(p + vec2f(0.04, 0.0), 0.13, 2.0);
    let bend = a.xy * 0.10 + b.xy * 0.05 + c.xy * 0.12 + d.xy * 0.14;
    let wet = clamp(a.z + b.z + c.z + d.z, 0.0, 1.0);

    // A drop shows the view upside down. Dry glass is misted.
    var light = outside(p - bend, flash) * mix(0.8, 1.35, wet);
    light += scene.colors[7].rgb * wet * 0.014;
    let shine = clamp(dot(a.xy + c.xy + d.xy, vec2f(-0.6, -0.8)), 0.0, 1.0);
    light += scene.colors[15].rgb * pow(shine, 5.0) * 0.22;

    // Fine rain falls outside.
    let fall = vec2f(p.x * 75.0 + p.y * 4.0, p.y * 3.0 - scene.time * 1.5);
    let id = vec2f(floor(fall.x), floor(fall.y + 9.0 * random(vec2f(floor(fall.x), 3.0))));
    let streak = exp(-pow((fract(fall.x) - 0.5) * 7.0, 2.0)) * step(0.8 - 0.25 * more, random(id));
    light += scene.colors[12].rgb * streak * 0.022;

    light *= 1.0 + 0.5 * scene.voice;
    return scene.ground.rgb + light + alerts(pixel) * 0.7;
}
