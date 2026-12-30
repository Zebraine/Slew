struct Frame {
    viewport: vec2f,
    scale: f32,
    is_srgb: u32,
    origin: vec2f,
    target_size: vec2f,
}

@group(0) @binding(0) var<uniform> frame: Frame;
@group(1) @binding(0) var bitmap: texture_2d<f32>;
@group(1) @binding(1) var nearest_sampler: sampler;
@group(1) @binding(2) var linear_sampler: sampler;

fn corner(i: u32) -> vec2f {
    return vec2f(f32(i & 1u), f32(i >> 1u));
}

fn position(p: vec2f) -> vec4f {
    let uv = (frame.origin + p * frame.scale) / frame.target_size;
    return vec4f(uv * vec2f(2, -2) + vec2f(-1, 1), 0, 1);
}

fn srgb_to_linear(rgb: vec3f) -> vec3f {
    return select(pow((rgb + 0.055) / 1.055, vec3f(2.4)), rgb / 12.92, rgb <= vec3f(0.04045));
}

fn premultiply(color: vec4f) -> vec4f {
    // The desktop resolves sRGB attachments after all document blending.
    return vec4f(color.rgb * color.a, color.a);
}

struct Shape {
    @builtin(position) pos: vec4f,
    @location(0) @interpolate(flat) bounds: vec4f,
    @location(1) @interpolate(flat) fill: vec4f,
    @location(2) @interpolate(flat) stroke: vec4f,
    @location(3) @interpolate(flat) style: vec3f,
    @location(4) @interpolate(flat) kind: u32,
}

@vertex
fn shape_vertex(@builtin(vertex_index) i: u32,
                @location(0) bounds: vec4f,
                @location(1) fill: vec4f,
                @location(2) stroke: vec4f,
                @location(3) style: vec3f,
                @location(4) kind: u32) -> Shape {
    var margin = 1.5 / frame.scale;
    if kind == 2u {
        // Segment bounds are endpoints. Include the stroke on either side.
        margin += 0.5 * style.y;
    }
    let lo = min(bounds.xy, bounds.zw) - margin;
    let hi = max(bounds.xy, bounds.zw) + margin;
    return Shape(position(mix(lo, hi, corner(i))), bounds, premultiply(fill), premultiply(stroke), style, kind);
}

fn sd_rounded_box(p: vec2f, half_size: vec2f, radius: f32) -> f32 {
    let q = abs(p) - half_size + radius;
    return length(max(q, vec2f(0))) + min(max(q.x, q.y), 0.0) - radius;
}

fn coverage(distance: f32) -> f32 {
    return saturate(0.5 - distance * frame.scale);
}

// Intersection with a pixel footprint, including subpixel-wide boxes.
fn box_coverage(p: vec2f, half_size: vec2f) -> f32 {
    let q = abs(p) * frame.scale;
    let h = half_size * frame.scale;
    let overlap = saturate(min(h - q + 0.5, h * 2.0));
    return overlap.x * overlap.y;
}

@fragment
fn shape_fragment(s: Shape) -> @location(0) vec4f {
    let a = s.bounds.xy;
    let b = s.bounds.zw;
    let p = (s.pos.xy - frame.origin) / frame.scale - 0.5 * (a + b);
    let radius = s.style.x;
    let half_width = 0.5 * s.style.y;
    let offset = s.style.z;
    if s.kind == 2u {
        // Project onto tangent and normal. Only the normal gets a stroke outset.
        let tangent = normalize(b - a);
        let local = vec2f(dot(p, tangent), dot(p, vec2f(-tangent.y, tangent.x)));
        return s.stroke * box_coverage(local, vec2f(0.5 * length(b - a), half_width));
    }

    var fill_distance: f32;
    var band: f32;
    if s.kind == 1u {
        fill_distance = length(p) - radius;
        band = coverage(fill_distance - half_width) - coverage(fill_distance + half_width);
    } else {
        let fill_size = 0.5 * (b - a) - (half_width + offset);
        let stroke_size = fill_size + offset;
        let stroke_radius = select(0.0, max(radius + offset, 0.0), radius > 0.0);
        fill_distance = sd_rounded_box(p, fill_size, radius);
        // Keep square miters on unrounded boxes, including wide outside strokes.
        let outer_radius = select(0.0, stroke_radius + half_width, radius > 0.0);
        let outer = sd_rounded_box(p, stroke_size + half_width, outer_radius);
        let inner = sd_rounded_box(p, stroke_size - half_width, max(stroke_radius - half_width, 0.0));
        band = coverage(outer) - coverage(inner);
    }
    let fill = s.fill * coverage(fill_distance);
    let stroke = s.stroke * band;
    return stroke + fill * (1.0 - stroke.a);
}

struct Grid {
    @builtin(position) pos: vec4f,
    @location(0) @interpolate(flat) dots: vec4f,
    @location(1) @interpolate(flat) color: vec4f,
}

@vertex
fn grid_vertex(@builtin(vertex_index) i: u32, @location(0) bounds: vec4f,
               @location(1) dots: vec4f, @location(2) color: vec4f) -> Grid {
    return Grid(position(mix(bounds.xy, bounds.zw, corner(i))), dots, premultiply(color));
}

@fragment
fn grid_fragment(g: Grid) -> @location(0) vec4f {
    let p = (g.pos.xy - frame.origin) / frame.scale;
    let origin = g.dots.xy;
    let spacing = g.dots.z;
    let center = origin + round((p - origin) / spacing) * spacing;
    if any(center < origin) || any(center > frame.viewport) {
        return vec4f(0);
    }
    if g.dots.w == 0.0 {
        let pixel = floor(center * frame.scale + frame.origin);
        return select(vec4f(0), g.color, all(floor(g.pos.xy) == pixel));
    }
    return g.color * box_coverage(p - center, vec2f(0.5 * g.dots.w));
}

struct Quad {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat) exact: u32,
}

@vertex
fn quad_vertex(@builtin(vertex_index) i: u32, @location(0) dest: vec4f,
               @location(1) uv: vec4f, @location(2) exact: u32) -> Quad {
    let t = corner(i);
    return Quad(position(mix(dest.xy, dest.zw, t)), mix(uv.xy, uv.zw, t), exact);
}

@fragment
fn quad_fragment(q: Quad) -> @location(0) vec4f {
    var texel: vec4f;
    if q.exact != 0u {
        texel = textureSampleLevel(bitmap, nearest_sampler, q.uv, 0);
    } else {
        texel = textureSampleLevel(bitmap, linear_sampler, q.uv, 0);
    }
    if frame.is_srgb == 0u {
        return texel;
    }
    if texel.a <= 0.0 {
        return vec4f(0.0);
    }
    let straight = clamp(texel.rgb / texel.a, vec3f(0.0), vec3f(1.0));
    return vec4f(srgb_to_linear(straight) * texel.a, texel.a);
}
