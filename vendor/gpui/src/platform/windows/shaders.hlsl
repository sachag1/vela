#include "alpha_correction.hlsl"

cbuffer GlobalParams: register(b0) {
    float4 gamma_ratios;
    float2 global_viewport_size;
    float grayscale_enhanced_contrast;
    uint _pad;
};

Texture2D<float4> t_sprite: register(t0);
SamplerState s_sprite: register(s0);

struct Bounds {
    float2 origin;
    float2 size;
};

struct Corners {
    float top_left;
    float top_right;
    float bottom_right;
    float bottom_left;
};

struct Edges {
    float top;
    float right;
    float bottom;
    float left;
};

struct Hsla {
    float h;
    float s;
    float l;
    float a;
};

struct LinearColorStop {
    Hsla color;
    float percentage;
};

struct Background {
    // 0u is Solid
    // 1u is LinearGradient
    // 2u is PatternSlash
    uint tag;
    // 0u is sRGB linear color
    // 1u is Oklab color
    uint color_space;
    Hsla solid;
    float gradient_angle_or_pattern_height;
    LinearColorStop colors[2];
    uint pad;
};

struct GradientColor {
  float4 solid;
  float4 color0;
  float4 color1;
};

struct AtlasTextureId {
    uint index;
    uint kind;
};

struct AtlasBounds {
    int2 origin;
    int2 size;
};

struct AtlasTile {
    AtlasTextureId texture_id;
    uint tile_id;
    uint padding;
    AtlasBounds bounds;
};

struct TransformationMatrix {
    float2x2 rotation_scale;
    float2 translation;
};

static const float M_PI_F = 3.141592653f;
static const float3 GRAYSCALE_FACTORS = float3(0.2126f, 0.7152f, 0.0722f);

float4 to_device_position_impl(float2 position) {
    float2 device_position = position / global_viewport_size * float2(2.0, -2.0) + float2(-1.0, 1.0);
    return float4(device_position, 0., 1.);
}

float4 to_device_position(float2 unit_vertex, Bounds bounds) {
    float2 position = unit_vertex * bounds.size + bounds.origin;
    return to_device_position_impl(position);
}

float4 distance_from_clip_rect_impl(float2 position, Bounds clip_bounds) {
    float2 tl = position - clip_bounds.origin;
    float2 br = clip_bounds.origin + clip_bounds.size - position;
    return float4(tl.x, br.x, tl.y, br.y);
}

float4 distance_from_clip_rect(float2 unit_vertex, Bounds bounds, Bounds clip_bounds) {
    float2 position = unit_vertex * bounds.size + bounds.origin;
    return distance_from_clip_rect_impl(position, clip_bounds);
}

float4 distance_from_clip_rect_transformed(float2 unit_vertex, Bounds bounds, Bounds clip_bounds, TransformationMatrix transformation) {
    float2 position = unit_vertex * bounds.size + bounds.origin;
    float2 transformed = mul(position, transformation.rotation_scale) + transformation.translation;
    return distance_from_clip_rect_impl(transformed, clip_bounds);
}

// Convert linear RGB to sRGB
float3 linear_to_srgb(float3 color) {
    return pow(color, float3(2.2, 2.2, 2.2));
}

// Convert sRGB to linear RGB
float3 srgb_to_linear(float3 color) {
    return pow(color, float3(1.0 / 2.2, 1.0 / 2.2, 1.0 / 2.2));
}

/// Hsla to linear RGBA conversion.
float4 hsla_to_rgba(Hsla hsla) {
    float h = hsla.h * 6.0; // Now, it's an angle but scaled in [0, 6) range
    float s = hsla.s;
    float l = hsla.l;
    float a = hsla.a;

    float c = (1.0 - abs(2.0 * l - 1.0)) * s;
    float x = c * (1.0 - abs(fmod(h, 2.0) - 1.0));
    float m = l - c / 2.0;

    float r = 0.0;
    float g = 0.0;
    float b = 0.0;

    if (h >= 0.0 && h < 1.0) {
        r = c;
        g = x;
        b = 0.0;
    } else if (h >= 1.0 && h < 2.0) {
        r = x;
        g = c;
        b = 0.0;
    } else if (h >= 2.0 && h < 3.0) {
        r = 0.0;
        g = c;
        b = x;
    } else if (h >= 3.0 && h < 4.0) {
        r = 0.0;
        g = x;
        b = c;
    } else if (h >= 4.0 && h < 5.0) {
        r = x;
        g = 0.0;
        b = c;
    } else {
        r = c;
        g = 0.0;
        b = x;
    }

    float4 rgba;
    rgba.x = (r + m);
    rgba.y = (g + m);
    rgba.z = (b + m);
    rgba.w = a;
    return rgba;
}

// Converts a sRGB color to the Oklab color space.
// Reference: https://bottosson.github.io/posts/oklab/#converting-from-linear-srgb-to-oklab
float4 srgb_to_oklab(float4 color) {
    // Convert non-linear sRGB to linear sRGB
    color = float4(srgb_to_linear(color.rgb), color.a);

    float l = 0.4122214708 * color.r + 0.5363325363 * color.g + 0.0514459929 * color.b;
    float m = 0.2119034982 * color.r + 0.6806995451 * color.g + 0.1073969566 * color.b;
    float s = 0.0883024619 * color.r + 0.2817188376 * color.g + 0.6299787005 * color.b;

    float l_ = pow(l, 1.0/3.0);
    float m_ = pow(m, 1.0/3.0);
    float s_ = pow(s, 1.0/3.0);

    return float4(
        0.2104542553 * l_ + 0.7936177850 * m_ - 0.0040720468 * s_,
        1.9779984951 * l_ - 2.4285922050 * m_ + 0.4505937099 * s_,
        0.0259040371 * l_ + 0.7827717662 * m_ - 0.8086757660 * s_,
        color.a
    );
}

// Converts an Oklab color to the sRGB color space.
float4 oklab_to_srgb(float4 color) {
    float l_ = color.r + 0.3963377774 * color.g + 0.2158037573 * color.b;
    float m_ = color.r - 0.1055613458 * color.g - 0.0638541728 * color.b;
    float s_ = color.r - 0.0894841775 * color.g - 1.2914855480 * color.b;

    float l = l_ * l_ * l_;
    float m = m_ * m_ * m_;
    float s = s_ * s_ * s_;

    float3 linear_rgb = float3(
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s
    );

    // Convert linear sRGB to non-linear sRGB
    return float4(linear_to_srgb(linear_rgb), color.a);
}

// This approximates the error function, needed for the gaussian integral
float2 erf(float2 x) {
    float2 s = sign(x);
    float2 a = abs(x);
    x = 1. + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
    x *= x;
    return s - s / (x * x);
}

float blur_along_x(float x, float y, float sigma, float corner, float2 half_size) {
    float delta = min(half_size.y - corner - abs(y), 0.);
    float curved = half_size.x - corner + sqrt(max(0., corner * corner - delta * delta));
    float2 integral = 0.5 + 0.5 * erf((x + float2(-curved, curved)) * (sqrt(0.5) / sigma));
    return integral.y - integral.x;
}

// A standard gaussian function, used for weighting samples
float gaussian(float x, float sigma) {
    return exp(-(x * x) / (2. * sigma * sigma)) / (sqrt(2. * M_PI_F) * sigma);
}

float4 over(float4 below, float4 above) {
    float4 result;
    float alpha = above.a + below.a * (1.0 - above.a);
    result.rgb = (above.rgb * above.a + below.rgb * below.a * (1.0 - above.a)) / alpha;
    result.a = alpha;
    return result;
}

float2 to_tile_position(float2 unit_vertex, AtlasTile tile) {
    float2 atlas_size;
    t_sprite.GetDimensions(atlas_size.x, atlas_size.y);
    return (float2(tile.bounds.origin) + unit_vertex * float2(tile.bounds.size)) / atlas_size;
}

// Selects corner radius based on quadrant.
float pick_corner_radius(float2 center_to_point, Corners corner_radii) {
    if (center_to_point.x < 0.) {
        if (center_to_point.y < 0.) {
            return corner_radii.top_left;
        } else {
            return corner_radii.bottom_left;
        }
    } else {
        if (center_to_point.y < 0.) {
            return corner_radii.top_right;
        } else {
            return corner_radii.bottom_right;
        }
    }
}

float4 to_device_position_transformed(float2 unit_vertex, Bounds bounds,
                                      TransformationMatrix transformation) {
    float2 position = unit_vertex * bounds.size + bounds.origin;
    float2 transformed = mul(position, transformation.rotation_scale) + transformation.translation;
    float2 device_position = transformed / global_viewport_size * float2(2.0, -2.0) + float2(-1.0, 1.0);
    return float4(device_position, 0.0, 1.0);
}

// Implementation of quad signed distance field
float quad_sdf_impl(float2 corner_center_to_point, float corner_radius) {
    if (corner_radius == 0.0) {
        // Fast path for unrounded corners
        return max(corner_center_to_point.x, corner_center_to_point.y);
    } else {
        // Signed distance of the point from a quad that is inset by corner_radius
        // It is negative inside this quad, and positive outside
        float signed_distance_to_inset_quad =
            // 0 inside the inset quad, and positive outside
            length(max(float2(0.0, 0.0), corner_center_to_point)) +
            // 0 outside the inset quad, and negative inside
            min(0.0, max(corner_center_to_point.x, corner_center_to_point.y));

        return signed_distance_to_inset_quad - corner_radius;
    }
}

float quad_sdf(float2 pt, Bounds bounds, Corners corner_radii) {
    float2 half_size = bounds.size / 2.;
    float2 center = bounds.origin + half_size;
    float2 center_to_point = pt - center;
    float corner_radius = pick_corner_radius(center_to_point, corner_radii);
    float2 corner_to_point = abs(center_to_point) - half_size;
    float2 corner_center_to_point = corner_to_point + corner_radius;
    return quad_sdf_impl(corner_center_to_point, corner_radius);
}

GradientColor prepare_gradient_color(uint tag, uint color_space, Hsla solid, LinearColorStop colors[2]) {
    GradientColor output;
    if (tag == 0 || tag == 2) {
        output.solid = hsla_to_rgba(solid);
    } else if (tag == 1) {
        output.color0 = hsla_to_rgba(colors[0].color);
        output.color1 = hsla_to_rgba(colors[1].color);

        // Prepare color space in vertex for avoid conversion
        // in fragment shader for performance reasons
        if (color_space == 1) {
            // Oklab
            output.color0 = srgb_to_oklab(output.color0);
            output.color1 = srgb_to_oklab(output.color1);
        }
    }

    return output;
}

float2x2 rotate2d(float angle) {
    float s = sin(angle);
    float c = cos(angle);
    return float2x2(c, -s, s, c);
}

float4 gradient_color(Background background,
                      float2 position,
                      Bounds bounds,
                      float4 solid_color, float4 color0, float4 color1) {
    float4 color;

    switch (background.tag) {
        case 0:
            color = solid_color;
            break;
        case 1: {
            // -90 degrees to match the CSS gradient angle.
            float gradient_angle = background.gradient_angle_or_pattern_height;
            float radians = (fmod(gradient_angle, 360.0) - 90.0) * (M_PI_F / 180.0);
            float2 direction = float2(cos(radians), sin(radians));

            // Expand the short side to be the same as the long side
            if (bounds.size.x > bounds.size.y) {
                direction.y *= bounds.size.y / bounds.size.x;
            } else {
                direction.x *=  bounds.size.x / bounds.size.y;
            }

            // Get the t value for the linear gradient with the color stop percentages.
            float2 half_size = bounds.size * 0.5;
            float2 center = bounds.origin + half_size;
            float2 center_to_point = position - center;
            float t = dot(center_to_point, direction) / length(direction);
            // Check the direct to determine the use x or y
            if (abs(direction.x) > abs(direction.y)) {
                t = (t + half_size.x) / bounds.size.x;
            } else {
                t = (t + half_size.y) / bounds.size.y;
            }

            // Adjust t based on the stop percentages
            t = (t - background.colors[0].percentage)
                / (background.colors[1].percentage
                - background.colors[0].percentage);
            t = clamp(t, 0.0, 1.0);

            switch (background.color_space) {
                case 0:
                    color = lerp(color0, color1, t);
                    break;
                case 1: {
                    float4 oklab_color = lerp(color0, color1, t);
                    color = oklab_to_srgb(oklab_color);
                    break;
                }
            }
            break;
        }
        case 2: {
            float gradient_angle_or_pattern_height = background.gradient_angle_or_pattern_height;
            float pattern_width = (gradient_angle_or_pattern_height / 65535.0f) / 255.0f;
            float pattern_interval = fmod(gradient_angle_or_pattern_height, 65535.0f) / 255.0f;
            float pattern_height = pattern_width + pattern_interval;
            float stripe_angle = M_PI_F / 4.0;
            float pattern_period = pattern_height * sin(stripe_angle);
            float2x2 rotation = rotate2d(stripe_angle);
            float2 relative_position = position - bounds.origin;
            float2 rotated_point = mul(relative_position, rotation);
            float pattern = fmod(rotated_point.x, pattern_period);
            float distance = min(pattern, pattern_period - pattern) - pattern_period * (pattern_width / pattern_height) /  2.0f;
            color = solid_color;
            color.a *= saturate(0.5 - distance);
            break;
        }
    }

    return color;
}

// Returns the dash velocity of a corner given the dash velocity of the two
// sides, by returning the slower velocity (larger dashes).
//
// Since 0 is used for dash velocity when the border width is 0 (instead of
// +inf), this returns the other dash velocity in that case.
//
// An alternative to this might be to appropriately interpolate the dash
// velocity around the corner, but that seems overcomplicated.
float corner_dash_velocity(float dv1, float dv2) {
    if (dv1 == 0.0) {
        return dv2;
    } else if (dv2 == 0.0) {
        return dv1;
    } else {
        return min(dv1, dv2);
    }
}

// Returns alpha used to render antialiased dashes.
// `t` is within the dash when `fmod(t, period) < length`.
float dash_alpha(
    float t, float period, float length, float dash_velocity,
    float antialias_threshold
) {
    float half_period = period / 2.0;
    float half_length = length / 2.0;
    // Value in [-half_period, half_period]
    // The dash is in [-half_length, half_length]
    float centered = fmod(t + half_period - half_length, period) - half_period;
    // Signed distance for the dash, negative values are inside the dash
    float signed_distance = abs(centered) - half_length;
    // Antialiased alpha based on the signed distance
    return saturate(antialias_threshold - signed_distance / dash_velocity);
}

// This approximates distance to the nearest point to a quarter ellipse in a way
// that is sufficient for anti-aliasing when the ellipse is not very eccentric.
// The components of `point` are expected to be positive.
//
// Negative on the outside and positive on the inside.
float quarter_ellipse_sdf(float2 pt, float2 radii) {
    // Scale the space to treat the ellipse like a unit circle
    float2 circle_vec = pt / radii;
    float unit_circle_sdf = length(circle_vec) - 1.0;
    // Approximate up-scaling of the length by using the average of the radii.
    //
    // TODO: A better solution would be to use the gradient of the implicit
    // function for an ellipse to approximate a scaling factor.
    return unit_circle_sdf * (radii.x + radii.y) * -0.5;
}

/*
**
**              Quads
**
*/

struct Quad {
    uint order;
    uint border_style;
    Bounds bounds;
    Bounds content_mask;
    Background background;
    Hsla border_color;
    Corners corner_radii;
    Edges border_widths;
};

struct QuadVertexOutput {
    nointerpolation uint quad_id: TEXCOORD0;
    float4 position: SV_Position;
    nointerpolation float4 border_color: COLOR0;
    nointerpolation float4 background_solid: COLOR1;
    nointerpolation float4 background_color0: COLOR2;
    nointerpolation float4 background_color1: COLOR3;
    float4 clip_distance: SV_ClipDistance;
};

struct QuadFragmentInput {
    nointerpolation uint quad_id: TEXCOORD0;
    float4 position: SV_Position;
    nointerpolation float4 border_color: COLOR0;
    nointerpolation float4 background_solid: COLOR1;
    nointerpolation float4 background_color0: COLOR2;
    nointerpolation float4 background_color1: COLOR3;
};

StructuredBuffer<Quad> quads: register(t1);

QuadVertexOutput quad_vertex(uint vertex_id: SV_VertexID, uint quad_id: SV_InstanceID) {
    float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
    Quad quad = quads[quad_id];
    float4 device_position = to_device_position(unit_vertex, quad.bounds);

    GradientColor gradient = prepare_gradient_color(
        quad.background.tag,
        quad.background.color_space,
        quad.background.solid,
        quad.background.colors
    );
    float4 clip_distance = distance_from_clip_rect(unit_vertex, quad.bounds, quad.content_mask);
    float4 border_color = hsla_to_rgba(quad.border_color);

    QuadVertexOutput output;
    output.position = device_position;
    output.border_color = border_color;
    output.quad_id = quad_id;
    output.background_solid = gradient.solid;
    output.background_color0 = gradient.color0;
    output.background_color1 = gradient.color1;
    output.clip_distance = clip_distance;
    return output;
}

float4 quad_fragment(QuadFragmentInput input): SV_Target {
    Quad quad = quads[input.quad_id];
    float4 background_color = gradient_color(quad.background, input.position.xy, quad.bounds,
    input.background_solid, input.background_color0, input.background_color1);

    bool unrounded = quad.corner_radii.top_left == 0.0 &&
        quad.corner_radii.top_right == 0.0 &&
        quad.corner_radii.bottom_left == 0.0 &&
        quad.corner_radii.bottom_right == 0.0;

    // Fast path when the quad is not rounded and doesn't have any border
    if (quad.border_widths.top == 0.0 &&
        quad.border_widths.left == 0.0 &&
        quad.border_widths.right == 0.0 &&
        quad.border_widths.bottom == 0.0 &&
        unrounded) {
        return background_color;
    }

    float2 size = quad.bounds.size;
    float2 half_size = size / 2.;
    float2 the_point = input.position.xy - quad.bounds.origin;
    float2 center_to_point = the_point - half_size;

    // Signed distance field threshold for inclusion of pixels. 0.5 is the
    // minimum distance between the center of the pixel and the edge.
    const float antialias_threshold = 0.5;

    // Radius of the nearest corner
    float corner_radius = pick_corner_radius(center_to_point, quad.corner_radii);

    float2 border = float2(
        center_to_point.x < 0.0 ? quad.border_widths.left : quad.border_widths.right,
        center_to_point.y < 0.0 ? quad.border_widths.top : quad.border_widths.bottom
    );

    // 0-width borders are reduced so that `inner_sdf >= antialias_threshold`.
    // The purpose of this is to not draw antialiasing pixels in this case.
    float2 reduced_border = float2(
        border.x == 0.0 ? -antialias_threshold : border.x,
        border.y == 0.0 ? -antialias_threshold : border.y
    );

    // Vector from the corner of the quad bounds to the point, after mirroring
    // the point into the bottom right quadrant. Both components are <= 0.
    float2 corner_to_point = abs(center_to_point) - half_size;

    // Vector from the point to the center of the rounded corner's circle, also
    // mirrored into bottom right quadrant.
    float2 corner_center_to_point = corner_to_point + corner_radius;

    // Whether the nearest point on the border is rounded
    bool is_near_rounded_corner =
        corner_center_to_point.x >= 0.0 &&
        corner_center_to_point.y >= 0.0;

    // Vector from straight border inner corner to point.
    //
    // 0-width borders are turned into width -1 so that inner_sdf is > 1.0 near
    // the border. Without this, antialiasing pixels would be drawn.
    float2 straight_border_inner_corner_to_point = corner_to_point + reduced_border;

    // Whether the point is beyond the inner edge of the straight border
    bool is_beyond_inner_straight_border =
        straight_border_inner_corner_to_point.x > 0.0 ||
        straight_border_inner_corner_to_point.y > 0.0;

    // Whether the point is far enough inside the quad, such that the pixels are
    // not affected by the straight border.
    bool is_within_inner_straight_border =
        straight_border_inner_corner_to_point.x < -antialias_threshold &&
        straight_border_inner_corner_to_point.y < -antialias_threshold;

    // Fast path for points that must be part of the background
    if (is_within_inner_straight_border && !is_near_rounded_corner) {
        return background_color;
    }

    // Signed distance of the point to the outside edge of the quad's border
    float outer_sdf = quad_sdf_impl(corner_center_to_point, corner_radius);

    // Approximate signed distance of the point to the inside edge of the quad's
    // border. It is negative outside this edge (within the border), and
    // positive inside.
    //
    // This is not always an accurate signed distance:
    // * The rounded portions with varying border width use an approximation of
    //   nearest-point-on-ellipse.
    // * When it is quickly known to be outside the edge, -1.0 is used.
    float inner_sdf = 0.0;
    if (corner_center_to_point.x <= 0.0 || corner_center_to_point.y <= 0.0) {
        // Fast paths for straight borders
        inner_sdf = -max(straight_border_inner_corner_to_point.x,
                        straight_border_inner_corner_to_point.y);
    } else if (is_beyond_inner_straight_border) {
        // Fast path for points that must be outside the inner edge
        inner_sdf = -1.0;
    } else if (reduced_border.x == reduced_border.y) {
        // Fast path for circular inner edge.
        inner_sdf = -(outer_sdf + reduced_border.x);
    } else {
        float2 ellipse_radii = max(float2(0.0, 0.0), float2(corner_radius, corner_radius) - reduced_border);
        inner_sdf = quarter_ellipse_sdf(corner_center_to_point, ellipse_radii);
    }

    // Negative when inside the border
    float border_sdf = max(inner_sdf, outer_sdf);

    float4 color = background_color;
    if (border_sdf < antialias_threshold) {
        float4 border_color = input.border_color;
        // Dashed border logic when border_style == 1
        if (quad.border_style == 1) {
            // Position along the perimeter in "dash space", where each dash
            // period has length 1
            float t = 0.0;

            // Total number of dash periods, so that the dash spacing can be
            // adjusted to evenly divide it
            float max_t = 0.0;

            // Border width is proportional to dash size. This is the behavior
            // used by browsers, but also avoids dashes from different segments
            // overlapping when dash size is smaller than the border width.
            //
            // Dash pattern: (2 * border width) dash, (1 * border width) gap
            const float dash_length_per_width = 2.0;
            const float dash_gap_per_width = 1.0;
            const float dash_period_per_width = dash_length_per_width + dash_gap_per_width;

            // Since the dash size is determined by border width, the density of
            // dashes varies. Multiplying a pixel distance by this returns a
            // position in dash space - it has units (dash period / pixels). So
            // a dash velocity of (1 / 10) is 1 dash every 10 pixels.
            float dash_velocity = 0.0;

            // Dividing this by the border width gives the dash velocity
            const float dv_numerator = 1.0 / dash_period_per_width;

            if (unrounded) {
                // When corners aren't rounded, the dashes are separately laid
                // out on each straight line, rather than around the whole
                // perimeter. This way each line starts and ends with a dash.
                bool is_horizontal = corner_center_to_point.x < corner_center_to_point.y;
                // Choosing the right border width for dashed borders.
                // TODO: A better solution exists taking a look at the whole file.
                // this does not fix single dashed borders at the corners
                float2 dashed_border = float2(
                    max(quad.border_widths.bottom, quad.border_widths.top),
                    max(quad.border_widths.right, quad.border_widths.left)
                );
                float border_width = is_horizontal ? dashed_border.x : dashed_border.y;
                dash_velocity = dv_numerator / border_width;
                t = is_horizontal ? the_point.x : the_point.y;
                t *= dash_velocity;
                max_t = is_horizontal ? size.x : size.y;
                max_t *= dash_velocity;
            } else {
                // When corners are rounded, the dashes are laid out clockwise
                // around the whole perimeter.

                float r_tr = quad.corner_radii.top_right;
                float r_br = quad.corner_radii.bottom_right;
                float r_bl = quad.corner_radii.bottom_left;
                float r_tl = quad.corner_radii.top_left;

                float w_t = quad.border_widths.top;
                float w_r = quad.border_widths.right;
                float w_b = quad.border_widths.bottom;
                float w_l = quad.border_widths.left;

                // Straight side dash velocities
                float dv_t = w_t <= 0.0 ? 0.0 : dv_numerator / w_t;
                float dv_r = w_r <= 0.0 ? 0.0 : dv_numerator / w_r;
                float dv_b = w_b <= 0.0 ? 0.0 : dv_numerator / w_b;
                float dv_l = w_l <= 0.0 ? 0.0 : dv_numerator / w_l;

                // Straight side lengths in dash space
                float s_t = (size.x - r_tl - r_tr) * dv_t;
                float s_r = (size.y - r_tr - r_br) * dv_r;
                float s_b = (size.x - r_br - r_bl) * dv_b;
                float s_l = (size.y - r_bl - r_tl) * dv_l;

                float corner_dash_velocity_tr = corner_dash_velocity(dv_t, dv_r);
                float corner_dash_velocity_br = corner_dash_velocity(dv_b, dv_r);
                float corner_dash_velocity_bl = corner_dash_velocity(dv_b, dv_l);
                float corner_dash_velocity_tl = corner_dash_velocity(dv_t, dv_l);

                // Corner lengths in dash space
                float c_tr = r_tr * (M_PI_F / 2.0) * corner_dash_velocity_tr;
                float c_br = r_br * (M_PI_F / 2.0) * corner_dash_velocity_br;
                float c_bl = r_bl * (M_PI_F / 2.0) * corner_dash_velocity_bl;
                float c_tl = r_tl * (M_PI_F / 2.0) * corner_dash_velocity_tl;

                // Cumulative dash space upto each segment
                float upto_tr = s_t;
                float upto_r = upto_tr + c_tr;
                float upto_br = upto_r + s_r;
                float upto_b = upto_br + c_br;
                float upto_bl = upto_b + s_b;
                float upto_l = upto_bl + c_bl;
                float upto_tl = upto_l + s_l;
                max_t = upto_tl + c_tl;

                if (is_near_rounded_corner) {
                    float radians = atan2(corner_center_to_point.y, corner_center_to_point.x);
                    float corner_t = radians * corner_radius;

                    if (center_to_point.x >= 0.0) {
                        if (center_to_point.y < 0.0) {
                            dash_velocity = corner_dash_velocity_tr;
                            // Subtracted because radians is pi/2 to 0 when
                            // going clockwise around the top right corner,
                            // since the y axis has been flipped
                            t = upto_r - corner_t * dash_velocity;
                        } else {
                            dash_velocity = corner_dash_velocity_br;
                            // Added because radians is 0 to pi/2 when going
                            // clockwise around the bottom-right corner
                            t = upto_br + corner_t * dash_velocity;
                        }
                    } else {
                        if (center_to_point.y >= 0.0) {
                            dash_velocity = corner_dash_velocity_bl;
                            // Subtracted because radians is pi/1 to 0 when
                            // going clockwise around the bottom-left corner,
                            // since the x axis has been flipped
                            t = upto_l - corner_t * dash_velocity;
                        } else {
                            dash_velocity = corner_dash_velocity_tl;
                            // Added because radians is 0 to pi/2 when going
                            // clockwise around the top-left corner, since both
                            // axis were flipped
                            t = upto_tl + corner_t * dash_velocity;
                        }
                    }
                } else {
                    // Straight borders
                    bool is_horizontal = corner_center_to_point.x < corner_center_to_point.y;
                    if (is_horizontal) {
                        if (center_to_point.y < 0.0) {
                            dash_velocity = dv_t;
                            t = (the_point.x - r_tl) * dash_velocity;
                        } else {
                            dash_velocity = dv_b;
                            t = upto_bl - (the_point.x - r_bl) * dash_velocity;
                        }
                    } else {
                        if (center_to_point.x < 0.0) {
                            dash_velocity = dv_l;
                            t = upto_tl - (the_point.y - r_tl) * dash_velocity;
                        } else {
                            dash_velocity = dv_r;
                            t = upto_r + (the_point.y - r_tr) * dash_velocity;
                        }
                    }
                }
            }
            float dash_length = dash_length_per_width / dash_period_per_width;
            float desired_dash_gap = dash_gap_per_width / dash_period_per_width;

            // Straight borders should start and end with a dash, so max_t is
            // reduced to cause this.
            max_t -= unrounded ? dash_length : 0.0;
            if (max_t >= 1.0) {
                // Adjust dash gap to evenly divide max_t
                float dash_count = floor(max_t);
                float dash_period = max_t / dash_count;
                border_color.a *= dash_alpha(t, dash_period, dash_length, dash_velocity, antialias_threshold);
            } else if (unrounded) {
                // When there isn't enough space for the full gap between the
                // two start / end dashes of a straight border, reduce gap to
                // make them fit.
                float dash_gap = max_t - dash_length;
                if (dash_gap > 0.0) {
                    float dash_period = dash_length + dash_gap;
                    border_color.a *= dash_alpha(t, dash_period, dash_length, dash_velocity, antialias_threshold);
                }
            }
        }

        // Blend the border on top of the background and then linearly interpolate
        // between the two as we slide inside the background.
        float4 blended_border = over(background_color, border_color);
        color = lerp(background_color, blended_border,
                    saturate(antialias_threshold - inner_sdf));
    }

    return color * float4(1.0, 1.0, 1.0, saturate(antialias_threshold - outer_sdf));
}

/*
**
**              Shadows
**
*/

struct Shadow {
    uint order;
    float blur_radius;
    Bounds bounds;
    Corners corner_radii;
    Bounds content_mask;
    Hsla color;
};

struct ShadowVertexOutput {
    nointerpolation uint shadow_id: TEXCOORD0;
    float4 position: SV_Position;
    nointerpolation float4 color: COLOR;
    float4 clip_distance: SV_ClipDistance;
};

struct ShadowFragmentInput {
  nointerpolation uint shadow_id: TEXCOORD0;
  float4 position: SV_Position;
  nointerpolation float4 color: COLOR;
};

StructuredBuffer<Shadow> shadows: register(t1);

ShadowVertexOutput shadow_vertex(uint vertex_id: SV_VertexID, uint shadow_id: SV_InstanceID) {
    float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
    Shadow shadow = shadows[shadow_id];

    float margin = 3.0 * shadow.blur_radius;
    Bounds bounds = shadow.bounds;
    bounds.origin -= margin;
    bounds.size += 2.0 * margin;

    float4 device_position = to_device_position(unit_vertex, bounds);
    float4 clip_distance = distance_from_clip_rect(unit_vertex, bounds, shadow.content_mask);
    float4 color = hsla_to_rgba(shadow.color);

    ShadowVertexOutput output;
    output.position = device_position;
    output.color = color;
    output.shadow_id = shadow_id;
    output.clip_distance = clip_distance;

    return output;
}

float4 shadow_fragment(ShadowFragmentInput input): SV_TARGET {
    Shadow shadow = shadows[input.shadow_id];

    float2 half_size = shadow.bounds.size / 2.;
    float2 center = shadow.bounds.origin + half_size;
    float2 point0 = input.position.xy - center;
    float corner_radius = pick_corner_radius(point0, shadow.corner_radii);

    // The signal is only non-zero in a limited range, so don't waste samples
    float low = point0.y - half_size.y;
    float high = point0.y + half_size.y;
    float start = clamp(-3. * shadow.blur_radius, low, high);
    float end = clamp(3. * shadow.blur_radius, low, high);

    // Accumulate samples (we can get away with surprisingly few samples)
    float step = (end - start) / 4.;
    float y = start + step * 0.5;
    float alpha = 0.;
    for (int i = 0; i < 4; i++) {
        alpha += blur_along_x(point0.x, point0.y - y, shadow.blur_radius,
                            corner_radius, half_size) *
                gaussian(y, shadow.blur_radius) * step;
        y += step;
    }

    return input.color * float4(1., 1., 1., alpha);
}

/*
**
**              Path Rasterization
**
*/

struct PathRasterizationSprite {
    float2 xy_position;
    float2 st_position;
    Background color;
    Bounds bounds;
};

StructuredBuffer<PathRasterizationSprite> path_rasterization_sprites: register(t1);

struct PathVertexOutput {
    float4 position: SV_Position;
    float2 st_position: TEXCOORD0;
    nointerpolation uint vertex_id: TEXCOORD1;
    float4 clip_distance: SV_ClipDistance;
};

struct PathFragmentInput {
    float4 position: SV_Position;
    float2 st_position: TEXCOORD0;
    nointerpolation uint vertex_id: TEXCOORD1;
};

PathVertexOutput path_rasterization_vertex(uint vertex_id: SV_VertexID) {
    PathRasterizationSprite sprite = path_rasterization_sprites[vertex_id];

    PathVertexOutput output;
    output.position = to_device_position_impl(sprite.xy_position);
    output.st_position = sprite.st_position;
    output.vertex_id = vertex_id;
    output.clip_distance = distance_from_clip_rect_impl(sprite.xy_position, sprite.bounds);

    return output;
}

float4 path_rasterization_fragment(PathFragmentInput input): SV_Target {
    float2 dx = ddx(input.st_position);
    float2 dy = ddy(input.st_position);
    PathRasterizationSprite sprite = path_rasterization_sprites[input.vertex_id];

    Background background = sprite.color;
    Bounds bounds = sprite.bounds;

    float alpha;
    if (length(float2(dx.x, dy.x))) {
        alpha = 1.0;
    } else {
        float2 gradient = 2.0 * input.st_position.xx * float2(dx.x, dy.x) - float2(dx.y, dy.y);
        float f = input.st_position.x * input.st_position.x - input.st_position.y;
        float distance = f / length(gradient);
        alpha = saturate(0.5 - distance);
    }

    GradientColor gradient = prepare_gradient_color(
        background.tag, background.color_space, background.solid, background.colors);

    float4 color = gradient_color(background, input.position.xy, bounds,
        gradient.solid, gradient.color0, gradient.color1);
    return float4(color.rgb * color.a * alpha, alpha * color.a);
}

/*
**
**              Path Sprites
**
*/

struct PathSprite {
    Bounds bounds;
};

struct PathSpriteVertexOutput {
    float4 position: SV_Position;
    float2 texture_coords: TEXCOORD0;
};

StructuredBuffer<PathSprite> path_sprites: register(t1);

PathSpriteVertexOutput path_sprite_vertex(uint vertex_id: SV_VertexID, uint sprite_id: SV_InstanceID) {
    float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
    PathSprite sprite = path_sprites[sprite_id];

    // Don't apply content mask because it was already accounted for when rasterizing the path
    float4 device_position = to_device_position(unit_vertex, sprite.bounds);

    float2 screen_position = sprite.bounds.origin + unit_vertex * sprite.bounds.size;
    float2 texture_coords = screen_position / global_viewport_size;

    PathSpriteVertexOutput output;
    output.position = device_position;
    output.texture_coords = texture_coords;
    return output;
}

float4 path_sprite_fragment(PathSpriteVertexOutput input): SV_Target {
    return t_sprite.Sample(s_sprite, input.texture_coords);
}

/*
**
**              Underlines
**
*/

struct Underline {
    uint order;
    uint pad;
    Bounds bounds;
    Bounds content_mask;
    Hsla color;
    float thickness;
    uint wavy;
};

struct UnderlineVertexOutput {
  nointerpolation uint underline_id: TEXCOORD0;
  float4 position: SV_Position;
  nointerpolation float4 color: COLOR;
  float4 clip_distance: SV_ClipDistance;
};

struct UnderlineFragmentInput {
  nointerpolation uint underline_id: TEXCOORD0;
  float4 position: SV_Position;
  nointerpolation float4 color: COLOR;
};

StructuredBuffer<Underline> underlines: register(t1);

UnderlineVertexOutput underline_vertex(uint vertex_id: SV_VertexID, uint underline_id: SV_InstanceID) {
    float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
    Underline underline = underlines[underline_id];
    float4 device_position = to_device_position(unit_vertex, underline.bounds);
    float4 clip_distance = distance_from_clip_rect(unit_vertex, underline.bounds,
                                                    underline.content_mask);
    float4 color = hsla_to_rgba(underline.color);

    UnderlineVertexOutput output;
    output.position = device_position;
    output.color = color;
    output.underline_id = underline_id;
    output.clip_distance = clip_distance;
    return output;
}

float4 underline_fragment(UnderlineFragmentInput input): SV_Target {
    const float WAVE_FREQUENCY = 2.0;
    const float WAVE_HEIGHT_RATIO = 0.8;

    Underline underline = underlines[input.underline_id];
    if (underline.wavy) {
        float half_thickness = underline.thickness * 0.5;
        float2 origin = underline.bounds.origin;

        float2 st = ((input.position.xy - origin) / underline.bounds.size.y) - float2(0., 0.5);
        float frequency = (M_PI_F * WAVE_FREQUENCY * underline.thickness) / underline.bounds.size.y;
        float amplitude = (underline.thickness * WAVE_HEIGHT_RATIO) / underline.bounds.size.y;

        float sine = sin(st.x * frequency) * amplitude;
        float dSine = cos(st.x * frequency) * amplitude * frequency;
        float distance = (st.y - sine) / sqrt(1. + dSine * dSine);
        float distance_in_pixels = distance * underline.bounds.size.y;
        float distance_from_top_border = distance_in_pixels - half_thickness;
        float distance_from_bottom_border = distance_in_pixels + half_thickness;
        float alpha = saturate(
            0.5 - max(-distance_from_bottom_border, distance_from_top_border));
        return input.color * float4(1., 1., 1., alpha);
    } else {
        return input.color;
    }
}

/*
**
**              Monochrome sprites
**
*/

struct MonochromeSprite {
    uint order;
    uint pad;
    Bounds bounds;
    Bounds content_mask;
    Hsla color;
    AtlasTile tile;
    TransformationMatrix transformation;
};

struct MonochromeSpriteVertexOutput {
    float4 position: SV_Position;
    float2 tile_position: POSITION;
    nointerpolation float4 color: COLOR;
    float4 clip_distance: SV_ClipDistance;
};

struct MonochromeSpriteFragmentInput {
    float4 position: SV_Position;
    float2 tile_position: POSITION;
    nointerpolation float4 color: COLOR;
    float4 clip_distance: SV_ClipDistance;
};

StructuredBuffer<MonochromeSprite> mono_sprites: register(t1);

MonochromeSpriteVertexOutput monochrome_sprite_vertex(uint vertex_id: SV_VertexID, uint sprite_id: SV_InstanceID) {
    float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
    MonochromeSprite sprite = mono_sprites[sprite_id];
    float4 device_position =
        to_device_position_transformed(unit_vertex, sprite.bounds, sprite.transformation);
    float4 clip_distance = distance_from_clip_rect_transformed(unit_vertex, sprite.bounds, sprite.content_mask, sprite.transformation);
    float2 tile_position = to_tile_position(unit_vertex, sprite.tile);
    float4 color = hsla_to_rgba(sprite.color);

    MonochromeSpriteVertexOutput output;
    output.position = device_position;
    output.tile_position = tile_position;
    output.color = color;
    output.clip_distance = clip_distance;
    return output;
}

float4 monochrome_sprite_fragment(MonochromeSpriteFragmentInput input): SV_Target {
    float sample = t_sprite.Sample(s_sprite, input.tile_position).r;
    float alpha_corrected = apply_contrast_and_gamma_correction(sample, input.color.rgb, grayscale_enhanced_contrast, gamma_ratios);
    return float4(input.color.rgb, input.color.a * alpha_corrected);
}

/*
**
**              Polychrome sprites
**
*/

struct PolychromeSprite {
    uint order;
    uint pad;
    uint grayscale;
    float opacity;
    Bounds bounds;
    Bounds content_mask;
    Corners corner_radii;
    AtlasTile tile;
};

struct PolychromeSpriteVertexOutput {
    nointerpolation uint sprite_id: TEXCOORD0;
    float4 position: SV_Position;
    float2 tile_position: POSITION;
    float4 clip_distance: SV_ClipDistance;
};

struct PolychromeSpriteFragmentInput {
    nointerpolation uint sprite_id: TEXCOORD0;
    float4 position: SV_Position;
    float2 tile_position: POSITION;
};

StructuredBuffer<PolychromeSprite> poly_sprites: register(t1);

PolychromeSpriteVertexOutput polychrome_sprite_vertex(uint vertex_id: SV_VertexID, uint sprite_id: SV_InstanceID) {
    float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
    PolychromeSprite sprite = poly_sprites[sprite_id];
    float4 device_position = to_device_position(unit_vertex, sprite.bounds);
    float4 clip_distance = distance_from_clip_rect(unit_vertex, sprite.bounds,
                                                    sprite.content_mask);
    float2 tile_position = to_tile_position(unit_vertex, sprite.tile);

    PolychromeSpriteVertexOutput output;
    output.position = device_position;
    output.tile_position = tile_position;
    output.sprite_id = sprite_id;
    output.clip_distance = clip_distance;
    return output;
}

float4 polychrome_sprite_fragment(PolychromeSpriteFragmentInput input): SV_Target {
    PolychromeSprite sprite = poly_sprites[input.sprite_id];
    float4 sample = t_sprite.Sample(s_sprite, input.tile_position);
    float distance = quad_sdf(input.position.xy, sprite.bounds, sprite.corner_radii);

    float4 color = sample;
    if ((sprite.grayscale & 0xFFu) != 0u) {
        float3 grayscale = dot(color.rgb, GRAYSCALE_FACTORS);
        color = float4(grayscale, sample.a);
    }
    color.a *= sprite.opacity * saturate(0.5 - distance);
    return color;
}

/*
**
**              Horizon (Vela: the background of the empty window)
**
*/

struct HorizonSprite {
    Bounds bounds;
    Bounds content_mask;
    float time;
    float3 planet;    // centre, radius
    float3 sunrise;   // angle on the edge, daylight, height above the edge
    float3 pointer;   // place, presence
    float opacity;
    float corner;
    uint kind;        // planet, eclipse, chrome, ember
    float3 colours[9]; // base, far sky, near sky, edge, two fringes, sun, warm sky, second arc
};

struct HorizonVertexOutput {
    nointerpolation uint sprite_id: TEXCOORD0;
    float4 position: SV_Position;
    float4 clip_distance: SV_ClipDistance;
};

struct HorizonFragmentInput {
    nointerpolation uint sprite_id: TEXCOORD0;
    float4 position: SV_Position;
};

StructuredBuffer<HorizonSprite> horizons: register(t1);

HorizonVertexOutput horizon_vertex(uint vertex_id: SV_VertexID, uint sprite_id: SV_InstanceID) {
    float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
    HorizonSprite sprite = horizons[sprite_id];
    HorizonVertexOutput output;
    output.position = to_device_position(unit_vertex, sprite.bounds);
    output.clip_distance = distance_from_clip_rect(unit_vertex, sprite.bounds, sprite.content_mask);
    output.sprite_id = sprite_id;
    return output;
}

float horizon_hash(float2 p) {
    float3 q = frac(p.xyx * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return frac((q.x + q.y) * q.z);
}

float3 horizon_star_layer(float2 p, float time, float cell, float seed, float rarity, float sharpness, float strength, float rays) {
    float2 g = p * cell;
    float2 id = floor(g);
    float2 f = frac(g) - 0.5;
    float chosen = horizon_hash(id + seed);
    float2 at = (float2(horizon_hash(id + 3.1), horizon_hash(id + 7.7)) - 0.5) * 0.7;
    float2 d = (f - at) / cell;
    float twinkle = 0.62 + 0.38 * sin(time * (0.7 + 2.0 * horizon_hash(id + 1.3)) + 40.0 * chosen);
    float core = exp(-dot(d, d) * sharpness);
    float2 a = abs(d);
    float cross_rays = rays * (exp(-a.x * 2600.0 - a.y * 160.0) + exp(-a.y * 2600.0 - a.x * 160.0));
    float3 tint = lerp(float3(0.75, 0.84, 1.0), float3(1.0, 0.9, 0.78), horizon_hash(id + 5.5));
    return step(rarity, chosen) * twinkle * (core * strength + cross_rays) * tint;
}

float3 horizon_stars(float2 p, float time, float fine) {
    // In a thumbnail, a star keeps about the size of a pixel.
    float sharp = fine * fine;
    return horizon_star_layer(p, time, 26.0, 0.0, 0.80, 900000.0 * sharp, 0.75, 0.0)
         + horizon_star_layer(p, time, 11.0, 19.0, 0.93, 260000.0 * sharp, 1.4, 0.55 * sharp);
}

float3 horizon_planet(HorizonSprite sprite, float2 size, float2 pixel) {
    float time = sprite.time;
    float2 p = (pixel - 0.5 * size) / size.y;
    float fine = min(size.y / 160.0, 1.0);
    float2 mouse = sprite.pointer.xy;
    float presence = sprite.pointer.z;
    float t = time * 0.05;
    float day = clamp(sprite.sunrise.y, 0.0, 1.3);

    // The mouse: everything shifts a little, and the light comes to it.
    p += mouse * 0.02 * presence;
    float2 reach = p - mouse;
    float near_mouse = exp(-dot(reach, reach) * 11.0) * presence;

    // The edge of the planet: a very large circle that barely swells.
    float radius = sprite.planet.z;
    float2 centre = sprite.planet.xy + float2(0.05 * sin(t * 1.3), 0.035 * sin(t * 1.7));
    float2 ray = p - centre;
    float d = length(ray) - radius;
    float angle = atan2(ray.x, ray.y);
    float along = angle * radius;
    d += 0.02 * sin(along * 2.6 + t * 2.4) + 0.011 * sin(along * 5.2 - t * 1.8);
    d -= 0.03 * near_mouse;

    // The dust glitters: each grain moves gently from one value to the next.
    float beat = time * 1.6;
    float dust = lerp(horizon_hash(pixel + floor(beat) * 13.0),
                      horizon_hash(pixel + (floor(beat) + 1.0) * 13.0),
                      smoothstep(0.0, 1.0, frac(beat)));
    float3 colour = sprite.colours[0] * (1.0 + 0.6 * (0.5 - p.y));
    float sky = smoothstep(-0.0015, 0.0015, d);

    float2 drift = p + float2(t * 0.03, 0.0);
    float3 stars = horizon_stars(drift, time, fine);
    colour += stars * sky * smoothstep(0.02, 0.3, d) * (1.0 + 2.5 * near_mouse) * (1.0 - 0.5 * min(day, 1.0));

    // The sun: first a point of the edge lights up, then a disc comes out of it.
    float sun_angle = sprite.sunrise.x + 0.05 * sin(t * 1.1);
    float spread = (angle - sun_angle) * radius / (0.14 + 0.11 * day);
    float sun = exp(-spread * spread);
    float dawn = 0.35 + 0.65 * smoothstep(0.0, 0.8, day);

    // The halo: dense at the edge, then an ever sparser dust.
    float away_from_edge = max(d, 0.0);
    float halo = exp(-away_from_edge * (5.5 - 2.4 * min(day, 1.0))) * (1.0 + 0.7 * sun * dawn + 0.9 * near_mouse);
    float specks = smoothstep(0.0, 0.3, min(halo, 1.0) * 1.25 - dust);
    float3 blue = lerp(sprite.colours[1], sprite.colours[2], exp(-away_from_edge * 13.0));
    colour += sky * blue * (0.30 * halo + 0.95 * halo * specks);

    // The edge itself: a white line, then a warm fringe inside.
    colour += sky * float3(1.0, 0.97, 0.92) * exp(-away_from_edge * 420.0) * (1.2 + 2.6 * sun * dawn + 2.0 * near_mouse);
    colour += sky * sprite.colours[3] * exp(-away_from_edge * 60.0) * (0.55 + 0.8 * sun * dawn);
    float inner = max(-d, 0.0);
    float side = 0.5 + 0.5 * sin(along * 1.7 + t * 1.5 + 0.6);
    float3 warm = lerp(sprite.colours[4], sprite.colours[5], side);
    float glow_in = exp(-inner * 16.0);
    colour += (1.0 - sky) * warm
        * (exp(-inner * 95.0) * 0.95 + glow_in * 0.22 * smoothstep(0.0, 0.3, glow_in * 1.2 - dust))
        * (1.0 + 0.9 * sun * dawn + 1.2 * near_mouse);

    // The glare: a warm core, a long horizontal streak, and the sky warming up around.
    float height = sprite.sunrise.z;
    float2 spot = p - (centre + (radius + height) * float2(sin(sun_angle), cos(sun_angle)));
    float away = length(spot);
    float core = exp(-away * away * 90.0) + 0.45 * exp(-away * 7.0);
    float disc = (1.0 - smoothstep(0.028, 0.05, away)) * smoothstep(0.0, 0.04, height);
    float streak = exp(-abs(spot.y) * 130.0) * exp(-abs(spot.x) * 3.2);
    colour += sprite.colours[6] * (core * (0.1 + 0.9 * sky) + streak * 0.8 * (0.3 + 0.7 * sky)) * dawn * 0.75;
    colour += sky * (float3(1.0, 0.95, 0.86) * disc * 1.2
        + sprite.colours[7] * exp(-away * 3.4) * 0.3 * smoothstep(0.4, 1.0, day));

    // A second arc, further away, barely visible.
    float arc = abs(length(p - float2(-1.35, 1.25)) - 1.42 - 0.01 * sin(p.y * 3.0 + t * 2.0));
    float mist = exp(-arc * 12.0);
    colour += sprite.colours[8]
        * (exp(-arc * 300.0) * 0.35 + mist * 0.10 * smoothstep(0.0, 0.3, mist - dust))
        * smoothstep(0.0, 0.25, d);
    colour += (horizon_hash(pixel) - 0.5) * 0.02;
    return colour;
}

float horizon_noise(float2 p) {
    float2 i = floor(p);
    float2 f = frac(p);
    f = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    return lerp(lerp(horizon_hash(i), horizon_hash(i + float2(1.0, 0.0)), f.x),
                lerp(horizon_hash(i + float2(0.0, 1.0)), horizon_hash(i + float2(1.0, 1.0)), f.x), f.y);
}

float horizon_sheet(float2 p) {
    float sum = 0.0;
    float weight = 0.5;
    [unroll] for (int i = 0; i < 3; i++) {
        sum += weight * horizon_noise(p);
        p = float2(1.6 * p.x - 1.2 * p.y, 1.2 * p.x + 1.6 * p.y) + 7.3;
        weight *= 0.5;
    }
    return sum / 0.875;
}

// A slow liquid: noise displaced by noise, twice.
float horizon_flow(float2 p, float t) {
    float2 a = float2(horizon_sheet(p + float2(0.0, t)), horizon_sheet(p + float2(5.2, 1.3 - t)));
    float2 b = float2(horizon_sheet(p + 2.2 * a + float2(1.7, 9.2) + 0.6 * t),
                      horizon_sheet(p + 2.2 * a + float2(8.3, 2.8) - 0.5 * t));
    return horizon_sheet(p + 2.4 * b);
}

float3 horizon_eclipse(HorizonSprite sprite, float2 size, float2 pixel) {
    float2 p = (pixel - 0.5 * size) / size.y;
    float time = sprite.time;
    float t = time * 0.05;
    float day = saturate(sprite.sunrise.y);
    float presence = sprite.pointer.z;
    p += sprite.pointer.xy * 0.02 * presence;
    float2 ray = p - float2(0.0, 0.02);
    float2 mouse = sprite.pointer.xy - float2(0.0, 0.02);
    float2 to_mouse = mouse / max(length(mouse), 0.001);
    float drawn = presence * smoothstep(0.0, 0.12, length(mouse));
    float r = length(ray);
    const float radius = 0.285;

    // The mouse: the edge swells under it, the flames grow and lean towards it.
    float2 reach = ray - mouse;
    float near_mouse = exp(-dot(reach, reach) * 11.0) * presence;
    float d = r - radius - 0.035 * near_mouse;
    float away = max(d, 0.0);
    float facing = saturate(0.5 + 0.5 * dot(ray, to_mouse) / max(r, 0.001));
    facing *= facing;
    facing *= facing * drawn;
    float2 u = ray - to_mouse * 0.6 * away * drawn;
    u /= max(length(u), 0.001);

    // The corona: long uneven tongues, then fine threads.
    float dust = horizon_hash(pixel + 7.0);
    float wide = horizon_sheet(u * 1.5 + float2(3.0 + t * 0.7, 8.0));
    float fine = horizon_noise(u * 17.0 + float2(t * 1.6, away * 3.0));
    float thin = horizon_noise(u * 46.0 + float2(9.0, t * 2.0 - away * 5.0));
    float body = exp(-away * lerp(11.0, 2.1, smoothstep(0.28, 0.72, wide)) / (1.0 + 1.6 * facing));
    float threads = 0.35 + 0.75 * fine * fine + 0.55 * thin * thin;
    float outside = smoothstep(-0.0015, 0.0015, d);
    float grown = 0.45 + 0.55 * day;
    float3 colour = float3(0.008, 0.011, 0.026)
        + horizon_stars(p + float2(t * 0.03, 0.0), time, min(size.y / 160.0, 1.0)) * outside * smoothstep(0.06, 0.35, d) * (1.0 + 2.5 * near_mouse);
    float3 tint = lerp(float3(0.10, 0.17, 0.72), float3(0.62, 0.76, 1.0), exp(-away * 7.0));
    float specks = smoothstep(0.0, 0.3, body * threads * 1.3 - dust * 0.8);
    colour += outside * grown * tint * body * threads * (0.55 + 0.75 * specks) * (1.0 + 0.5 * facing);
    colour += outside * float3(1.0, 0.98, 0.94) * (exp(-away * 300.0) * 1.5 + exp(-away * 34.0) * 0.5 * threads) * grown;
    colour += outside * float3(1.0, 0.22, 0.34) * exp(-away * 120.0)
        * smoothstep(0.55, 0.8, horizon_noise(u * 6.0 + float2(2.0, t))) * 1.2;

    // The first ray of the sun, on the edge: it goes to face the mouse, and fades
    // on the way when it has to cross the disc.
    float a = 0.72 + 0.10 * sin(t * 1.2);
    float2 first = float2(sin(a), cos(a));
    float whole = 1.0;
    if (drawn > 0.0) {
        first = lerp(first, to_mouse, drawn);
        whole = length(first);
        first /= max(whole, 0.001);
        whole = smoothstep(0.0, 0.6, whole);
    }
    float2 from_mouse = first * radius - mouse;
    float2 s = ray - (radius + 0.035 * exp(-dot(from_mouse, from_mouse) * 11.0) * presence) * first;
    float spot = length(s);
    float2 q = float2(0.8 * s.x - 0.6 * s.y, 0.6 * s.x + 0.8 * s.y);
    float rays = exp(-abs(q.y) * 150.0 - abs(q.x) * 5.0) + exp(-abs(q.x) * 150.0 - abs(q.y) * 7.0);
    colour += whole * smoothstep(0.2, 1.0, day) * (0.12 + 0.88 * outside)
        * (float3(1.0, 0.93, 0.8) * (exp(-spot * spot * 900.0) * 2.2 + 0.6 * exp(-spot * 12.0))
           + float3(1.0, 0.85, 0.62) * rays * 0.75);
    return colour + (horizon_hash(pixel) - 0.5) * 0.02;
}

float3 horizon_chrome(HorizonSprite sprite, float2 size, float2 pixel) {
    float2 p = (pixel - 0.5 * size) / size.y;
    float2 p0 = p;
    // It pours in quickly, then settles.
    float t = sprite.time * 0.035 - 0.35 * (1.0 - saturate(sprite.sunrise.y));
    p += sprite.pointer.xy * 0.02 * sprite.pointer.z;
    // The mouse stirs the metal: its folds turn around it, and it swells there.
    float2 reach = p - sprite.pointer.xy;
    float press = exp(-dot(reach, reach) * 9.0) * sprite.pointer.z;
    float turned, straight;
    sincos(1.2 * press, turned, straight);
    p += (1.0 - 0.35 * press)
        * float2(straight * reach.x - turned * reach.y, turned * reach.x + straight * reach.y) - reach;
    float2 q = p * float2(0.42, 0.80) + float2(p.y * 0.25 + 3.0, 1.0);
    const float e = 0.006;
    float v = horizon_flow(q, t);
    float2 slope = float2(horizon_flow(q + float2(e, 0.0), t) - v, horizon_flow(q + float2(0.0, e), t) - v) / e;
    slope -= 11.0 * press * reach;
    float3 n = normalize(float3(-slope * 0.6, 1.0));
    float k = n.y * 1.5 + n.x * 0.8 + v * 1.6;
    float b = (0.5 + 0.5 * sin(k * 3.7 + p.x * 1.2 + 0.9)) * lerp(0.42, 1.0, max(press, smoothstep(0.10, 0.75, length(p * float2(0.75, 1.7)))));
    float3 colour = lerp(float3(0.008, 0.012, 0.03), float3(0.11, 0.17, 0.33), smoothstep(0.3, 0.8, b));
    colour = lerp(colour, float3(0.62, 0.72, 0.9), smoothstep(0.82, 0.92, b));
    colour = lerp(colour, float3(1.0, 1.0, 1.0), smoothstep(0.95, 0.985, b));
    float gold = smoothstep(0.45, 0.85, 0.5 + 0.5 * sin(k * 1.9 + 1.1)) * smoothstep(0.66, 0.74, b) * (1.0 - smoothstep(0.79, 0.86, b));
    colour = lerp(colour, float3(1.0, 0.62, 0.2), gold);
    // The window buttons sit on it: the metal stays dark under them.
    if (size.y >= 300.0)
        colour *= lerp(0.22, 1.0, smoothstep(0.045, 0.13, 0.5 - p0.y));
    return colour + (horizon_hash(pixel) - 0.5) * 0.035;
}

float3 horizon_heat(float x) {
    float3 c = lerp(float3(1.0, 0.98, 0.9), float3(1.0, 0.8, 0.22), smoothstep(0.0, 0.07, x));
    c = lerp(c, float3(1.0, 0.4, 0.1), smoothstep(0.05, 0.22, x));
    c = lerp(c, float3(0.92, 0.12, 0.42), smoothstep(0.18, 0.42, x));
    c = lerp(c, float3(0.36, 0.14, 0.86), smoothstep(0.38, 0.64, x));
    c = lerp(c, float3(0.05, 0.1, 0.48), smoothstep(0.6, 0.86, x));
    return lerp(c, float3(0.012, 0.018, 0.05), smoothstep(0.82, 1.25, x));
}

float3 horizon_ember(HorizonSprite sprite, float2 size, float2 pixel) {
    float2 p = (pixel - 0.5 * size) / size.y;
    float late = 1.0 - saturate(sprite.sunrise.y);
    float t = sprite.time * 0.03 - 0.25 * late;
    p += sprite.pointer.xy * 0.02 * sprite.pointer.z;
    // The mouse draws the fire: its edge climbs there, and its bands wind around it.
    float2 reach = p - sprite.pointer.xy;
    float near_mouse = exp(-dot(reach, reach) * 5.0) * sprite.pointer.z;
    float2 wound = p + 0.45 * near_mouse * float2(-reach.y, reach.x);
    float w = horizon_flow(wound * float2(0.75, 0.95) + float2(1.4, 6.0), t) - 0.5;
    // The burning edge climbs from below, then settles.
    float s = p.y - 0.42 * p.x + 0.30 + 0.10 * sin(p.x * 2.3 + t * 3.0) + w * 0.62 + 0.3 * late - 0.24 * near_mouse;
    // Only the edge climbs: deeper down the bands keep their colours under the mouse.
    float depth = -s - 0.24 * near_mouse * smoothstep(0.0, 0.5, -s);
    float a = depth * 2.1 + 0.05 * (horizon_sheet(p * float2(5.0, 9.0) + float2(0.0, -t * 8.0)) - 0.5) * smoothstep(0.0, 0.1, -s);
    float3 colour = lerp(float3(0.006, 0.008, 0.02), horizon_heat(a), smoothstep(-0.004, 0.002, a));
    colour += float3(1.0, 0.36, 0.12) * exp(-max(s, 0.0) * 16.0) * 0.30 * (1.0 + 1.2 * near_mouse) * step(0.0, s) * (0.55 + 0.9 * horizon_hash(pixel + 9.0));
    colour *= 0.86 + 0.32 * horizon_hash(pixel + 5.0) * smoothstep(0.1, 0.8, a);
    return colour + (horizon_hash(pixel) - 0.5) * 0.03;
}

float3 horizon_colour(HorizonSprite sprite, float2 size, float2 pixel) {
    [branch] switch (sprite.kind) {
        case 1: return horizon_eclipse(sprite, size, pixel);
        case 2: return horizon_chrome(sprite, size, pixel);
        case 3: return horizon_ember(sprite, size, pixel);
        default: return horizon_planet(sprite, size, pixel);
    }
}

float4 horizon_fragment(HorizonFragmentInput input): SV_Target {
    HorizonSprite sprite = horizons[input.sprite_id];
    float2 size = sprite.bounds.size;
    // The drawing counts from the bottom left corner.
    float2 pixel = float2(input.position.x - sprite.bounds.origin.x,
                          sprite.bounds.origin.y + size.y - input.position.y);
    // A thumbnail takes four samples per pixel: its lines are thinner than one.
    int side = size.y < 300.0 ? 2 : 1;
    float3 colour = float3(0.0, 0.0, 0.0);
    [loop] for (int i = 0; i < side * side; i++) {
        float2 shift = (float2(i % side, i / side) + 0.5) / side - 0.5;
        colour += saturate(horizon_colour(sprite, size, pixel + shift));
    }
    float2 corner = abs(pixel - 0.5 * size) - 0.5 * size + sprite.corner;
    float edge = length(max(corner, 0.0)) + min(max(corner.x, corner.y), 0.0) - sprite.corner;
    float cover = sprite.corner > 0.0 ? saturate(0.5 - edge) : 1.0;
    return float4(colour / (side * side), sprite.opacity * cover);
}

/*
**
**              Glass (Vela: buttons and panels edged with light)
**
*/

struct GlassSprite {
    Bounds bounds;
    Bounds content_mask;
    Bounds inside;
    float radius;
    float edge;
    float2 lamp;
    float reach;
    float dawn;
    float4 fill;
    float4 hot;
    float4 rim;
    float4 far;
    float4 inner;
    float4 below;
    float4 glow;
};

StructuredBuffer<GlassSprite> glasses: register(t1);

HorizonVertexOutput glass_vertex(uint vertex_id: SV_VertexID, uint sprite_id: SV_InstanceID) {
    float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
    GlassSprite sprite = glasses[sprite_id];
    HorizonVertexOutput output;
    output.position = to_device_position(unit_vertex, sprite.bounds);
    output.clip_distance = distance_from_clip_rect(unit_vertex, sprite.bounds, sprite.content_mask);
    output.sprite_id = sprite_id;
    return output;
}

// Puts a color over what is already there (premultiplied).
void glass_over(inout float4 under, float3 color, float alpha) {
    under = float4(color * alpha, alpha) + under * (1.0 - alpha);
}

float4 glass_fragment(HorizonFragmentInput input): SV_Target {
    GlassSprite sprite = glasses[input.sprite_id];
    float2 size = sprite.inside.size;
    float2 p = input.position.xy - sprite.inside.origin;
    float radius = min(sprite.radius, min(size.x, size.y) * 0.5);
    float d = quad_sdf_impl(abs(p - size * 0.5) - size * 0.5 + radius, radius);
    float covered = saturate(0.5 - d);
    float2 off = p - sprite.lamp;
    // Lit from below: the far edge stays almost dark, however wide the shape is.
    if (sprite.below.a > 0.0) off.y *= max(sprite.reach * 0.9 / max(size.y, 1.0), 1.0);
    float t = length(off) / max(sprite.reach, 1.0);
    float grain = (horizon_hash(input.position.xy) - 0.5) / 255.0;
    float4 drawn = 0.0;

    // Outside: only on the side of the light, never an even halo.
    float side = saturate(1.0 - t * 0.8);
    float spread = max(sprite.inside.origin.x - sprite.bounds.origin.x, 1.0);
    float away = saturate(1.0 - max(d, 0.0) / spread);
    glass_over(drawn, sprite.glow.rgb, sprite.glow.a * side * away * away * away * (1.0 - covered));

    // Inside.
    glass_over(drawn, sprite.fill.rgb, sprite.fill.a * covered);
    float low = length((p - float2(size.x * 0.5, size.y * 1.2)) / (size * float2(0.72, 1.15)));
    glass_over(drawn, sprite.below.rgb, saturate(sprite.below.a * smoothstep(1.0, 0.0, low) + grain) * covered);
    float near = length((p - sprite.lamp) / (max(sprite.reach, 1.0) * float2(1.0, 0.6)));
    float pool = saturate(1.0 - near);
    glass_over(drawn, sprite.inner.rgb, saturate(sprite.inner.a * pool * pool + grain) * covered);

    // The line of light.
    float3 tint = lerp(sprite.hot.rgb, sprite.rim.rgb, saturate(t / 0.34));
    float strength = lerp(sprite.hot.a, sprite.rim.a, saturate(t / 0.34));
    float fade = smoothstep(0.34, 1.0, t);
    tint = lerp(tint, sprite.far.rgb, fade);
    strength = lerp(strength, sprite.far.a, fade);
    float ring = covered * saturate(0.5 + d + sprite.edge) * step(0.01, sprite.edge);
    glass_over(drawn, tint, strength * ring);

    // A click: a small sunrise climbs from the bottom, then goes out.
    if (sprite.dawn > 0.0) {
        float up = saturate(sprite.dawn / 0.35);
        up = 1.0 - (1.0 - up) * (1.0 - up);
        float sun = length((p - float2(size.x * 0.5, size.y * (1.9 - 0.9 * up))) / (size * float2(0.75, 1.25)));
        float light = smoothstep(1.0, 0.15, sun) * smoothstep(1.0, 0.4, sprite.dawn);
        glass_over(drawn, lerp(float3(1.0, 0.55, 0.2), float3(1.0, 0.93, 0.74), light), light * 0.85 * covered);
    }
    return float4(drawn.rgb / max(drawn.a, 0.0001), drawn.a);
}
