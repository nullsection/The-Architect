// Draws the background of a theme, or what is in its place.

struct Corner {
    @builtin(position) at: vec4f,
    @location(0) place: vec2f,
}
@vertex
fn architect_corners(@builtin(vertex_index) i: u32) -> Corner {
    let place = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return Corner(vec4f(place.x * 2.0 - 1.0, 1.0 - place.y * 2.0, 0.0, 1.0), place);
}
@fragment
fn architect_pixel(in: Corner) -> @location(0) vec4f {
    let color = clamp(background(in.place * scene.size), vec3f(0.0), vec3f(1.0));
    return vec4f(color, 1.0);
}
