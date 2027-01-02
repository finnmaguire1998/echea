// Draws every kind of primitive, so a whole scene keeps its painting order
// in a single draw call. All positions are in display pixels.

struct Globals {
    viewport: vec2f,
}
@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var masks: texture_2d<f32>;
@group(0) @binding(2) var colors: texture_2d<f32>;

const QUAD: u32 = 0;
const LINE: u32 = 1;
const GLYPH: u32 = 2;
const COLOR_GLYPH: u32 = 3;
const TRIANGLE: u32 = 4;
const ARC: u32 = 5;
const SHADOW: u32 = 6;
const IMAGE: u32 = 7;

struct Instance {
    // Line: start and end points. Triangle: first two corners. Others: left, top, right, bottom.
    // For an arc, that is the box around its whole circle.
    @location(0) shape: vec4f,
    // Left, top, right, bottom.
    @location(1) clip: vec4f,
    @location(2) color: vec4f,
    // Glyphs: position in the atlas. Image: the part of the atlas to show. Triangle: third corner. Arc: the direction of its middle,
    // then the cosine and sine of half its sweep.
    @location(3) border_color: vec4f,
    // Kind, then corner radius, rounding or half line width, then border width or blur.
    @location(4) params: vec4f,
}

struct Varying {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) shape: vec4f,
    @location(1) @interpolate(flat) clip: vec4f,
    @location(2) @interpolate(flat) color: vec4f,
    @location(3) @interpolate(flat) border_color: vec4f,
    @location(4) @interpolate(flat) params: vec4f,
}

@vertex
fn vertex(@builtin(vertex_index) index: u32, in: Instance) -> Varying {
    let corner = vec2f(f32(index & 1u), f32(index >> 1u));
    var pixel: vec2f;
    if u32(in.params.x) == LINE {
        // A box around the line, turned to match its direction. One extra
        // pixel on each side leaves room for the soft edge.
        let along = in.shape.zw - in.shape.xy;
        let len = length(along);
        let dir = select(vec2f(1.0, 0.0), along / len, len > 0.0);
        let side = vec2f(-dir.y, dir.x);
        let reach = in.params.y + 1.0;
        pixel = in.shape.xy
            + dir * mix(-reach, len + reach, corner.x)
            + side * mix(-reach, reach, corner.y);
    } else if u32(in.params.x) == TRIANGLE {
        let reach = in.params.y + 1.0;
        let low = min(min(in.shape.xy, in.shape.zw), in.border_color.xy) - reach;
        let high = max(max(in.shape.xy, in.shape.zw), in.border_color.xy) + reach;
        pixel = mix(low, high, corner);
    } else {
        // Half of a shadow's blur is outside its box.
        let reach = select(1.0, in.params.z * 0.5 + 1.0, u32(in.params.x) == SHADOW);
        let low = max(in.shape.xy - reach, in.clip.xy - 1.0);
        let high = min(in.shape.zw + reach, in.clip.zw + 1.0);
        pixel = mix(low, max(low, high), corner);
    }
    let ndc = pixel / globals.viewport * 2.0 - 1.0;
    return Varying(
        vec4f(ndc.x, -ndc.y, 0.0, 1.0),
        in.shape, in.clip, in.color, in.border_color, in.params,
    );
}

// Distances are in pixels: negative inside a shape, positive outside.

fn box_distance(p: vec2f, box: vec4f, radius: f32) -> f32 {
    let half_size = (box.zw - box.xy) * 0.5;
    let q = abs(p - (box.xy + box.zw) * 0.5) - half_size + radius;
    return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

// Distance to the middle of a line.
fn line_distance(p: vec2f, a: vec2f, b: vec2f) -> f32 {
    let ab = b - a;
    let t = clamp(dot(p - a, ab) / max(dot(ab, ab), 1e-6), 0.0, 1.0);
    return length(p - a - ab * t);
}

// Distance to the middle of an arc's line. The ends are measured from the middle of the arc,
// so both sides of it are the same.
fn arc_distance(p: vec2f, radius: f32, middle: vec2f, end: vec2f) -> f32 {
    let q = vec2f(dot(middle, p), abs(turn(middle, p)));
    let past_end = turn(end, q) > 0.0;
    return select(abs(length(p) - radius), length(q - end * radius), past_end);
}

// Distance to the edge of a triangle, whichever way its corners run.
fn triangle_distance(p: vec2f, a: vec2f, b: vec2f, c: vec2f) -> f32 {
    let edge = min(line_distance(p, a, b), min(line_distance(p, b, c), line_distance(p, c, a)));
    let sides = vec3f(turn(b - a, p - a), turn(c - b, p - b), turn(a - c, p - c));
    let inside = all(sides >= vec3f(0.0)) || all(sides <= vec3f(0.0));
    return select(edge, -edge, inside);
}

fn turn(a: vec2f, b: vec2f) -> f32 {
    return a.x * b.y - a.y * b.x;
}

// How much of a pixel is covered, given the distance at its centre. Only right
// for shapes at least one pixel wide.
fn coverage(distance: f32) -> f32 {
    return clamp(0.5 - distance, 0.0, 1.0);
}

// How much of the pixel centred on p a box covers, for boxes of any size.
fn box_coverage(p: vec2f, box: vec4f) -> f32 {
    let overlap = min(p + 0.5, box.zw) - max(p - 0.5, box.xy);
    let sides = clamp(overlap, vec2f(0.0), vec2f(1.0));
    return sides.x * sides.y;
}

fn line_coverage(distance: f32, half_width: f32) -> f32 {
    let overlap = min(distance + 0.5, half_width) - max(distance - 0.5, -half_width);
    return clamp(overlap, 0.0, 1.0);
}

// The standard sRGB conversions between light and screen values, from 0 to 1.

fn to_screen(light: f32) -> f32 {
    return select(1.055 * pow(light, 1.0 / 2.4) - 0.055, light * 12.92, light <= 0.0031308);
}

fn to_linear(screen: f32) -> f32 {
    return select(pow((screen + 0.055) / 1.055, 2.4), screen / 12.92, screen <= 0.04045);
}

// Fonts are designed for soft edges mixed as screen values, but the graphics
// card mixes light. This returns the coverage that gives the same result. The
// background is unknown here, so light text is assumed to lie on something
// dark, and dark text on something light.
fn letter_coverage(covered: f32, color: vec4f) -> f32 {
    // The colour is already multiplied by its opacity, so undo that first.
    let light = dot(color.rgb / max(color.a, 1e-4), vec3f(0.2126, 0.7152, 0.0722));
    let ink = to_screen(clamp(light, 0.0, 1.0));
    let back = 1.0 - ink;
    // Middle grey gives no clue about the background.
    if abs(ink - back) < 0.02 {
        return covered;
    }
    let wanted = to_linear(mix(back, ink, covered));
    let part = (wanted - to_linear(back)) / (to_linear(ink) - to_linear(back));
    return clamp(part, 0.0, 1.0);
}

@fragment
fn fragment(in: Varying) -> @location(0) vec4f {
    let p = in.position.xy;
    let kind = u32(in.params.x);
    var color = in.color;
    if kind == TRIANGLE {
        let distance = triangle_distance(p, in.shape.xy, in.shape.zw, in.border_color.xy);
        color *= coverage(distance - in.params.y);
    } else if kind == ARC {
        let half_width = in.params.y;
        let center = (in.shape.xy + in.shape.zw) * 0.5;
        let radius = (in.shape.z - in.shape.x) * 0.5 - half_width;
        let distance = arc_distance(p - center, radius, in.border_color.xy, in.border_color.zw);
        color *= line_coverage(distance, half_width);
    } else if kind == SHADOW {
        let outwards = box_distance(p, in.shape, in.params.y) / in.params.z;
        color *= 1.0 - smoothstep(-0.5, 0.5, outwards);
    } else if kind == IMAGE {
        // Mixes the four dots around the place, without reaching outside the part shown.
        let part = in.border_color;
        let along = clamp((p - in.shape.xy) / (in.shape.zw - in.shape.xy), vec2f(0.0), vec2f(1.0));
        let at = part.xy + clamp(along * part.zw - 0.5, vec2f(0.0), part.zw - 1.0);
        let low = vec2i(floor(at));
        let high = vec2i(min(floor(at) + 1.0, part.xy + part.zw - 1.0));
        let t = fract(at);
        let top = mix(
            textureLoad(colors, low, 0),
            textureLoad(colors, vec2i(high.x, low.y), 0),
            t.x,
        );
        let bottom = mix(
            textureLoad(colors, vec2i(low.x, high.y), 0),
            textureLoad(colors, high, 0),
            t.x,
        );
        let dot = mix(top, bottom, t.y);
        color = vec4f(dot.rgb * dot.a, dot.a) * in.color.a;
        color *= box_coverage(p, in.shape);
    } else if kind >= GLYPH {
        // Glyph images match display pixels exactly, so no filtering is needed.
        let texel = vec2i(floor(p - in.shape.xy) + in.border_color.xy);
        if kind == GLYPH {
            color *= letter_coverage(textureLoad(masks, texel, 0).r, in.color);
        } else {
            let image = textureLoad(colors, texel, 0);
            color = vec4f(image.rgb * image.a, image.a) * in.color.a;
        }
        color *= box_coverage(p, in.shape);
    } else if kind == LINE {
        color *= line_coverage(line_distance(p, in.shape.xy, in.shape.zw), in.params.y);
    } else {
        let distance = box_distance(p, in.shape, in.params.y);
        if in.params.z > 0.0 {
            color = mix(in.border_color, color, coverage(distance + in.params.z));
        }
        // The distance shapes the corners. The box keeps thin shapes thin.
        color *= min(coverage(distance), box_coverage(p, in.shape));
    }
    return color * box_coverage(p, in.clip);
}
