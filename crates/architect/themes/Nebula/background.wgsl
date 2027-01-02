// Slow clouds of gas where stars are born. They stir while the agent works.

fn stars(p: vec2f, size: f32) -> f32 {
    let cell = floor(p * size);
    let spot = 0.2 + 0.6 * vec2f(random(cell + 1.7), random(cell + 9.2));
    let d = fract(p * size) - spot;
    let here = step(0.8, random(cell + size));
    let twinkle = 0.6 + 0.4 * sin(scene.time * (0.5 + random(cell)) + random(cell + 4.0) * 40.0);
    let rays = exp(-abs(d.x) * 60.0 - abs(d.y) * 9.0) + exp(-abs(d.y) * 60.0 - abs(d.x) * 9.0);
    return here * twinkle * (exp(-dot(d, d) * 300.0) + 0.25 * rays);
}

fn background(pixel: vec2f) -> vec3f {
    let p = (pixel - 0.5 * scene.size) / scene.size.y;
    let t = scene.time * 0.012 + scene.work * 0.06;
    let q = p * 1.5 + vec2f(t, 11.0);
    // Clouds pushed around by other clouds make filaments.
    let push = vec2f(clouds(q + vec2f(t, 1.7)), clouds(q + vec2f(8.3, -t)));
    let gas = clouds(q + push * 2.6);
    let veil = clouds(q * 1.7 - push * 1.5 + 5.0);

    let dense = smoothstep(0.35, 0.85, gas);
    var light = mix(scene.colors[5].rgb, scene.colors[1].rgb, smoothstep(0.35, 0.7, push.x)) * dense * 0.5;
    light += scene.colors[6].rgb * smoothstep(0.48, 0.85, veil) * 0.32;
    light += scene.colors[3].rgb * pow(dense, 4.0) * (0.3 + 0.5 * scene.busy + 0.6 * scene.voice);
    light *= 0.45 + 0.75 * smoothstep(0.25, 0.65, push.y);

    let shine = stars(p, 11.0) + 0.6 * stars(p + 3.3, 23.0) + 0.35 * stars(p + 7.7, 41.0);
    light += vec3f(shine) * (1.0 - 0.5 * dense);
    return scene.ground.rgb + light + alerts(pixel);
}
