// An old arcade game that plays itself: while the agent works, it shoots bugs.
// Every wave has 40 of them.

const ACROSS = 8;
const DOWN = 5;
const SHOTS = 40.0;
/// Shots in a wave, with a pause before the next one.
const WAVE = 46.0;

/// Whether a picture of 11 by 8 dots has one here.
fn dot_of(which: i32, frame: i32, at: vec2i) -> f32 {
    if at.x < 0 || at.x > 10 || at.y < 0 || at.y > 7 { return 0.0; }
    // Each number is one line of dots.
    var beetle = array<i32, 8>(260, 136, 508, 1501, 990, 1501, 508, 0);
    var moth = array<i32, 8>(1619, 1911, 1967, 1022, 508, 112, 32, 0);
    var spider = array<i32, 8>(1161, 762, 428, 1022, 508, 762, 1161, 0);
    var feet = array<i32, 6>(514, 1025, 80, 136, 260, 514);
    var line = beetle[at.y];
    if which == 1 { line = moth[at.y]; }
    if which == 2 { line = spider[at.y]; }
    if at.y == 7 { line = feet[which * 2 + frame]; }
    return f32((line >> u32(10 - at.x)) & 1);
}

fn background(pixel: vec2f) -> vec3f {
    // Everything is made of large dots, 190 from top to bottom.
    let unit = scene.size.y / 190.0;
    let spot = floor((pixel - vec2f(0.5 * scene.size.x, 0.0)) / unit);
    let inside = fract((pixel - vec2f(0.5 * scene.size.x, 0.0)) / unit);
    let screen = 0.8 + 0.2 * smoothstep(0.0, 0.25, min(inside.x, inside.y));
    let wide = floor(0.5 * scene.size.x / unit);
    var light = vec3f(0.0);

    // Stars fall slowly.
    for (var i = 0; i < 2; i++) {
        let k = f32(i);
        let at = vec2f(spot.x, spot.y - floor(scene.time * (2.0 + 3.0 * k) + scene.work * 6.0 * (k + 1.0)));
        let twinkle = 0.5 + 0.5 * sin(scene.time * 2.0 + random(at + 5.0) * 40.0);
        light += vec3f(0.6, 0.65, 1.0) * step(0.9985, random(at + k * 91.0)) * (0.2 + 0.3 * twinkle);
    }

    // How far the wave is, in shots.
    let now = (scene.work * 1.4) % WAVE;
    let shot = floor(now);
    let since = now - shot;
    let coming = smoothstep(0.0, 2.0, now + 4.0 * step(scene.work, 0.01));
    let beat = floor(scene.time * 1.5);
    let march = abs(beat % 24.0 - 12.0) * 2.0 - 12.0;
    let hop = floor(4.0 * scene.finished * abs(sin(scene.time * 12.0)));

    // The bugs. The lowest line goes first, in a mixed order.
    let apart = vec2f(20.0, 14.0);
    let corner = vec2f(march - 80.0, 46.0 - floor((1.0 - coming) * 120.0) - hop);
    let cell = floor((spot - corner) / apart);
    if cell.x >= 0.0 && cell.x < f32(ACROSS) && cell.y >= 0.0 && cell.y < f32(DOWN) {
        let column = i32(cell.x);
        let turn = f32((DOWN - 1 - i32(cell.y)) * ACROSS + (column * 3) % ACROSS);
        let at = spot - corner - cell * apart - vec2f(4.0, 3.0);
        var kind = 0;
        if cell.y < 1.0 { kind = 1; }
        if cell.y > 2.0 { kind = 2; }
        var color = scene.colors[2].rgb;
        if kind == 1 { color = scene.colors[5].rgb; }
        if kind == 2 { color = scene.colors[6].rgb; }
        let hit = now - turn - 0.6;
        if hit < 0.0 {
            light += color * dot_of(kind, i32(beat) % 2, vec2i(at)) * (0.5 + 0.2 * scene.voice);
        } else if hit < 0.5 {
            // It bursts into dots.
            let d = length(at - vec2f(5.0, 3.5));
            let ring = smoothstep(2.0, 0.0, abs(d - hit * 16.0));
            light += scene.colors[3].rgb * ring * step(0.45, random(at + turn)) * (1.0 - hit * 2.0);
        }
    }

    // The gunner moves to the column of the next shot.
    let next = min(shot, SHOTS - 1.0);
    let after = min(shot + 1.0, SHOTS - 1.0);
    let from_ = f32((i32(next) * 3) % ACROSS);
    let to = f32((i32(after) * 3) % ACROSS);
    let middle = march - 80.0 + 9.0;
    let gun = floor(middle + 20.0 * mix(from_, to, smoothstep(0.35, 0.95, since)));
    let g = abs(spot.x - gun);
    let low = spot.y - 176.0;
    let body = step(0.0, low) * step(low, 4.0) * step(g, 7.0 - step(low, 0.5));
    let barrel = step(-3.0, low) * step(low, 0.0) * step(g, 1.0 - step(low, -2.5));
    light += scene.colors[10].rgb * max(body, barrel) * 0.55;
    light += scene.colors[2].rgb * step(abs(spot.y - 184.0), 0.1) * 0.3;

    if shot < SHOTS && scene.work > 0.01 {
        let row = f32(DOWN - 1) - floor(shot / f32(ACROSS));
        let goal = 46.0 + row * apart.y + 8.0;
        let y = mix(172.0, goal, min(since / 0.6, 1.0));
        let x = floor(middle + 20.0 * from_);
        let bolt = step(abs(spot.x - x), 0.1) * step(abs(spot.y - y), 3.0) * step(since, 0.6);
        light += vec3f(1.0) * bolt * 0.9 * scene.busy;
    }

    // A saucer crosses while the agent needs you.
    let ship = vec2f(spot.x + wide - (scene.time * 45.0) % (2.0 * wide), spot.y - 12.0);
    let hull = step(length(ship / vec2f(9.0, 3.2)), 1.0) * (1.0 - step(abs(ship.y), 0.1) * step(1.0, abs(ship.x) % 4.0));
    light += scene.colors[1].rgb * max(hull, step(length(ship + vec2f(0.0, 3.0)), 3.4)) * 0.8 * scene.waiting;
    return scene.ground.rgb + light * screen + alerts(pixel);
}
