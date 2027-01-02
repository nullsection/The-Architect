// Shows a picture that is as large as the place it goes to, pixel for pixel.

@group(0) @binding(0) var picture: texture_2d<f32>;

struct Corner {
    @builtin(position) at: vec4f,
    @location(0) place: vec2f,
}
@vertex
fn corners(@builtin(vertex_index) i: u32) -> Corner {
    let place = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return Corner(vec4f(place.x * 2.0 - 1.0, 1.0 - place.y * 2.0, 0.0, 1.0), place);
}
@fragment
fn copy(in: Corner) -> @location(0) vec4f {
    return textureLoad(picture, vec2i(in.place * vec2f(textureDimensions(picture))), 0);
}
