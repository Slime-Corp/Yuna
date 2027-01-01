#version 460

// One pixel of an entry of a render list: a client's buffer or a solid fill, premultiplied, in the
// gamma 2.2 it is blended in (ADR-0213). Everything is computed from the pixel's place, never
// interpolated, so that a pixel's colour does not depend on the rectangle it was drawn in: a frame
// drawn inside its damage equals the frame drawn whole.

// Compiled three times: with `FILL` defined for a fill, which has no texture; with `VIDEO` for a buffer
// in luma and chroma, a texture each; and without either for any other buffer.

// The functions' parameters, but the samplers, are `const`: glslang gives any other a variable, copied into at each
// call, and lavapipe held more memory with them (docs/measurements.md).

// How a buffer is read (`Contents` in plan.rs).
layout(constant_id = 0) const int CONTENTS = 1;
// A texel a pixel.
const int COPY = 1;
// The sampler's bilinear filter: a buffer drawn larger.
const int LINEAR = 2;
// The average of the texels a pixel covers: a buffer drawn smaller (ADR-0124).
const int AREA = 3;
// The same two for a video; one drawn at its own size takes the first, which then reads a texel of luma
// as it is.
const int VIDEO_LINEAR = 4;
const int VIDEO_AREA = 5;

// How the pixel joins what is behind it (`Join` in plan.rs).
layout(constant_id = 1) const int JOIN = 0;
// Replaces it: alpha 1, whatever the buffer's.
const int REPLACE = 0;
// Blended over it.
const int BLEND = 1;
// Blended over it, inside rounded corners: its own, its group's, or both.
const int ROUNDED = 2;

layout(push_constant) uniform Entry {
    vec2 to_clip;
    // The pixel whose corner shows `texel`: positions are counted from it, so that a 32-bit float
    // holds them whatever the entry's place.
    vec2 pixel;
    // The destination's left, top, right and bottom edges, in pixels.
    vec4 edges;
#ifdef VIDEO
    // Luma's texel at black, what takes the rest of a texel from 0 to 1, and the parts of red and of
    // blue in luma (`numbers` in video.rs).
    float black;
    float luma_gain;
    float red_part;
    float blue_part;
#else
    // A fill's colour, premultiplied.
    vec4 colour;
#endif
    // The texels from one pixel to the next: along x in xy, along y in zw.
    vec4 stride;
    // The part of the buffer read, in texels: its near corner, then its far one. For the bilinear
    // filter, the centres of the source's outermost texels: no texel outside it is ever read.
    vec4 bounds;
    vec2 texel;
    // Its own, times its groups'.
    float opacity;
    float radius;
    // The rounded box of the group whose corners cut it (ADR-0217).
    vec4 group_edges;
    float group_radius;
#ifdef VIDEO
    // Chroma's texel at grey, and what takes the rest of a texel from -0.5 to 0.5.
    float grey;
    float chroma_gain;
    // Where each chroma was taken, in halves of a pixel past the centre of the first that shares it: to the
    // right in the lowest bit, down in the others.
    uint chroma_site;
#else
    // 1 where the entry is opaque, whatever its texels' alpha; else 0.
    float solid;
#endif
};

layout(location = 0) out vec4 result;

#ifdef FILL

vec4 content(const vec2 place) {
    // A colour is never above 1: the bound changes nothing, but keeps llvmpipe off its shortcut for
    // shaders this simple, which reads every constant from the block's start (Mesa 26.3.2,
    // `emit_load_const` in lp_bld_nir_aos.c takes an offset for a colour). A number above 1 in the
    // shader is what makes it unfit for that shortcut.
    return min(colour, vec4(2.0));
}

#else

layout(set = 0, binding = 0) uniform sampler2D buffer_texture;

// The widest footprint averaged whole, in texels: a ratio of 1/4. A wider one is narrowed to its
// middle 4 texels on that axis, so that a pixel's cost is bounded.
const float WIDEST = 4.0;

// The average of the texels of `texels` within `half_span` of `centre`, none outside `box`.
vec4 average(sampler2D texels, const vec2 centre, const vec2 half_span, const vec4 box) {
    vec2 start = max(centre - half_span, box.xy);
    vec2 end = min(centre + half_span, box.zw);
    vec4 sum = vec4(0.0);
    for (float y = floor(start.y); y < end.y; y += 1.0) {
        float weight_y = min(end.y, y + 1.0) - max(start.y, y);
        vec4 row = vec4(0.0);
        for (float x = floor(start.x); x < end.x; x += 1.0) {
            float weight_x = min(end.x, x + 1.0) - max(start.x, x);
            row += weight_x * texelFetch(texels, ivec2(x, y), 0);
        }
        sum += weight_y * row;
    }
    // The weights add up to the footprint's area: dividing by it makes them add up to 1.
    vec2 span = max(end - start, vec2(1e-6));
    return sum / (span.x * span.y);
}

// The texels of `texels` around `centre`, filtered, none outside `box`, the centres of the outermost.
vec4 filtered(sampler2D texels, const vec2 centre, const vec4 box) {
    return textureLod(texels, clamp(centre, box.xy, box.zw) / vec2(textureSize(texels, 0)), 0.0);
}

// Half the texels that a pixel covers, on each axis.
vec2 covered() {
    return 0.5 * min(abs(stride.xy) + abs(stride.zw), vec2(WIDEST));
}

#ifdef VIDEO

// A chroma for each two columns and two rows of luma.
layout(set = 0, binding = 1) uniform sampler2D chroma_texture;

vec4 content(const vec2 place) {
    vec2 from = place - pixel;
    vec2 centre = texel + from.x * stride.xy + from.y * stride.zw;
    // The same point in the chroma's texels, and those that the source touches.
    vec2 taken = 0.5 * vec2(chroma_site & 1u, chroma_site >> 1);
    vec2 chroma_centre = 0.5 * (centre + 0.5 - taken);
    vec4 touched = vec4(floor(0.5 * bounds.xy), ceil(0.5 * bounds.zw));
    float luma;
    vec2 chroma;
    if (CONTENTS == VIDEO_AREA) {
        vec2 half_span = covered();
        luma = average(buffer_texture, centre, half_span, bounds).r;
        // A whole texel at least: narrower, it would show the texels' edges.
        chroma = average(chroma_texture, chroma_centre, max(0.5 * half_span, vec2(0.5)), touched).rg;
    } else {
        luma = filtered(buffer_texture, centre, bounds).r;
        chroma = filtered(chroma_texture, chroma_centre, touched + vec4(0.5, 0.5, -0.5, -0.5)).rg;
    }
    luma = luma_gain * (luma - black);
    chroma = chroma_gain * (chroma - grey);
    float red = luma + 2.0 * (1.0 - red_part) * chroma.y;
    float blue = luma + 2.0 * (1.0 - blue_part) * chroma.x;
    float green = (luma - red_part * red - blue_part * blue) / (1.0 - red_part - blue_part);
    // Codes past white, and colours that no red, green and blue give.
    return vec4(clamp(vec3(red, green, blue), 0.0, 1.0), 1.0);
}

#else

vec4 content(const vec2 place) {
    vec2 from = place - pixel;
    vec2 centre = texel + from.x * stride.xy + from.y * stride.zw;
    if (CONTENTS == COPY) {
        return texelFetch(buffer_texture, ivec2(floor(centre)), 0);
    }
    if (CONTENTS == LINEAR) {
        return filtered(buffer_texture, centre, bounds);
    }
    return average(buffer_texture, centre, covered(), bounds);
}

#endif

#endif

// How much of the pixel lies inside the rounded corners of `box`, from 0 to 1. The distances to its
// edges come first, which are exact: the same in the output and in a picture's image.
float coverage(const vec2 place, const vec4 box, const float rounding) {
    vec2 past = max(rounding - (place - box.xy), rounding - (box.zw - place));
    return clamp(rounding + 0.5 - length(max(past, 0.0)), 0.0, 1.0);
}

void main() {
    vec2 place = gl_FragCoord.xy;
    vec4 shown = content(place);
    if (JOIN == REPLACE) {
        result = vec4(shown.rgb, 1.0);
        return;
    }
    float weight = opacity;
    if (JOIN == ROUNDED) {
        weight *= coverage(place, edges, radius) * coverage(place, group_edges, group_radius);
    }
#ifndef VIDEO
    shown.a = max(shown.a, solid);
#endif
    result = shown * weight;
}
