// The producer packs BGRA8 in rows without a host-side staging buffer.
// The one instance carries the row width, avoiding per-frame uniform writes.
struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) width: u32,
}
@group(0) @binding(0) var<storage, read> pixels: array<u32>;

@vertex
fn vertex(@builtin(vertex_index) i: u32, @builtin(instance_index) width: u32) -> Vertex {
    let corners = array(vec2f(-1, -1), vec2f(3, -1), vec2f(-1, 3));
    return Vertex(vec4f(corners[i], 0, 1), width);
}

@fragment
fn fragment(in: Vertex) -> @location(0) vec4f {
    let index = u32(in.position.y) * in.width + u32(in.position.x);
    return vec4f(unpack4x8unorm(pixels[index]).bgr, 1.0);
}
