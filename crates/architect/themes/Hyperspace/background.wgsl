// Stars drift past. While the agent works they stretch into lines.

fn background(pixel: vec2f) -> vec3f {
    let p = (pixel - 0.5 * scene.size) / scene.size.y;
    let r = length(p);
    let turn = atan2(p.y, p.x) / 6.28319 + 0.5;
    let travel = scene.time * 0.035 + scene.work * 0.5;
    let warp = clamp(scene.busy + scene.finished * 0.5, 0.0, 1.0);

    var light = vec3f(0.0);
    for (var i = 0; i < 14; i++) {
        // Each layer is cut into slices, with one star in each.
        let layer = f32(i);
        let slices = 23.0 + layer * 7.0;
        let a = fract(turn + layer * 0.137) * slices;
        let id = vec2f(floor(a), layer * 31.0 + 5.0);
        let one = random(id);
        let two = random(id + 71.7);
        // 1 is far away, 0 is here.
        let far = 1.0 - fract(two + travel * (0.5 + one));
        let path = 0.03 + 0.16 * one;
        let head = path / far;
        let tail = path / (far + 0.002 + 0.22 * warp);
        let across = (fract(a) - 0.3 - 0.4 * two) / slices * 6.28319 * r;
        let along = max(max(tail - r, r - head), 0.0);
        let away = length(vec2f(across, along));
        let width = 0.0009 + 0.0022 * (1.0 - far);
        let star = exp(-away * away / (width * width)) + 0.12 * exp(-away / (width * 4.0));
        let bright = (1.0 - far) * smoothstep(0.0, 0.08, far) * (0.9 + scene.voice);
        light += mix(scene.colors[12].rgb, vec3f(1.0), one) * star * bright;
    }
    let haze = clouds(p * 2.5 + 3.0) * 0.07;
    let core = exp(-r * 5.0) * (0.08 + 0.3 * warp + 0.3 * scene.voice);
    light += scene.colors[4].rgb * (haze + core);
    return scene.ground.rgb + light + alerts(pixel);
}
