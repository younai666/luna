#version 460 core

#include <flutter/runtime_effect.glsl>

// True iOS-26 Soft Scroll Edge (`UIScrollEdgeEffect` `.soft`) — 2-pass separable
// variable-radius Gaussian progressive blur shader.
//
// Applied as two nested `ImageFiltered(ImageFilter.shader)` passes over the
// chat feed:
//   Pass 1: `uAxis = (1.0, 0.0)`, `uApplyAtten = 0.0` (horizontal blur)
//   Pass 2: `uAxis = (0.0, 1.0)`, `uApplyAtten = 1.0` (vertical blur
//           + smooth optical scrim attenuation + IGN 8-bit OLED dithering)
// The status edge and strong composer blur use the original 15 samples.
// Only the light composer transition uses 9.
//
// All vertical thresholds are normalized to [0..1] of `uSize.y` so ancestor
// transforms (such as sidebar parallax scale) never shift the soft scroll edge.

// Engine-populated physical size of the filtered feed texture.
uniform vec2 uSize;
// Logical viewport height in dp (used to derive exact effective DPR under any scale).
uniform float uViewportHeightDp;
// Normalized [0..1] vertical thresholds relative to viewport height.
uniform float uSafeTopNorm;
uniform float uTopCrispNorm;
uniform float uBotCrispNorm;
uniform float uBarTopNorm;
uniform float uBarBottomNorm;
// Blur direction axis: (1, 0) for Pass 1 (horizontal), (0, 1) for Pass 2 (vertical).
uniform vec2 uAxis;
// 0.0 on Pass 1 (blur only), 1.0 on Pass 2 (blur + optical scrim attenuation).
uniform float uApplyAtten;
// Previous composer ramp origin, retained for the original deep glass blur.
uniform float uLegacyBotCrispNorm;
// Solid page background revealed as the feed fades out.
uniform vec3 uCanvasColor;

// Engine-populated snapshot of the chat feed (Pass 1) or horizontally blurred feed (Pass 2).
uniform sampler2D uInput;

out vec4 fragColor;

const float kMainInverseWeightSum = 0.13746210932731628;

float quintic(float t) {
    return t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
}

vec3 softPair(vec2 fragPx, vec2 offset, vec2 invSize, vec2 safeSize) {
    vec2 lo = vec2(0.5);
    vec2 hi = safeSize - lo;
    return texture(uInput, clamp(fragPx + offset, lo, hi) * invSize).rgb +
           texture(uInput, clamp(fragPx - offset, lo, hi) * invSize).rgb;
}

void main() {
    vec2 fragPx = FlutterFragCoord().xy;
    vec2 safeSize = max(uSize, vec2(1.0));
    vec2 invSize = 1.0 / safeSize;
    vec2 uv = fragPx * invSize;

    float topCrispPx = uTopCrispNorm * safeSize.y;
    float botCrispPx = uBotCrispNorm * safeSize.y;

    // Fast path: crisp center viewport (~75% of screen) -> single texture tap.
    if (fragPx.y >= topCrispPx && fragPx.y <= botCrispPx) {
        fragColor = texture(uInput, uv);
        return;
    }

    float dpr = max(safeSize.y / max(uViewportHeightDp, 1.0), 1.0);
    float safeTopPx = uSafeTopNorm * safeSize.y;
    float barTopPx = uBarTopNorm * safeSize.y;
    float barBottomPx = uBarBottomNorm * safeSize.y;

    // The vertical pass is solid here. The horizontal pass can also skip
    // rows beyond its last reachable vertical tap (14 dp).
    float tail = uApplyAtten > 0.5 ? 0.5 : 14.5;
    if (fragPx.y >= barBottomPx + tail * dpr) {
        fragColor = vec4(uCanvasColor, 1.0);
        return;
    }

    float blurPx = 0.0;
    float atten = 1.0;
    bool useLightKernel = false;

    bool isTop = fragPx.y < topCrispPx;
    if (isTop) {
        float topFloor = safeTopPx * 0.15;
        float topSpan = max(topCrispPx - topFloor, 1.0);
        float tTop = clamp((topCrispPx - fragPx.y) / topSpan, 0.0, 1.0);
        float eTop = quintic(tTop);
        // Smooth progressive ramp (0dp -> 14dp) with zero visible transition seam.
        blurPx = (14.0 * dpr) * pow(eTop, 1.45);

        if (uApplyAtten > 0.5) {
            // Keep blurred bubbles softly luminous behind the floating top Liquid Glass
            // controls while fading into the canvas under the status bar.
            float headerDim = mix(1.0, 0.60, smoothstep(0.0, 0.80, eTop));
            float statusFeather = smoothstep(
                safeTopPx * 0.18,
                max(safeTopPx + 18.0 * dpr, 1.0),
                fragPx.y
            );
            atten = headerDim * mix(0.04, 1.0, statusFeather);
        }
    } else {
        float botSpan = max(barBottomPx - botCrispPx, 1.0);
        float tBot = clamp((fragPx.y - botCrispPx) / botSpan, 0.0, 1.0);
        float legacyCrispPx = uLegacyBotCrispNorm * safeSize.y;
        float legacySpan = max(barBottomPx - legacyCrispPx, 1.0);
        float legacyRamp = quintic(clamp((fragPx.y - legacyCrispPx) / legacySpan, 0.0, 1.0));
        // Delay the approach blur, then recover the exact original profile
        // beneath the glass rather than carrying a sparse kernel to its rim.
        float deepMix = smoothstep(barTopPx - 8.0 * dpr, barTopPx + 16.0 * dpr, fragPx.y);
        float deepBlurPx = (14.0 * dpr) * pow(legacyRamp, 1.05);
        blurPx = mix((12.0 * dpr) * quintic(tBot), deepBlurPx, deepMix);
        // Approximate only while the blur footprint is small; the original
        // sampler spacing is at most a texel here, including on high-DPR screens.
        useLightKernel = fragPx.y < barTopPx && blurPx <= 7.0;

        if (uApplyAtten > 0.5) {
            float approachDim = mix(1.0, 0.78, smoothstep(0.18, 0.88, tBot));
            float deepDim = mix(1.0, 0.72, smoothstep(0.0, 0.76, legacyRamp));
            float barDim = mix(approachDim, deepDim, deepMix);
            float exitStart = max(barTopPx + 24.0 * dpr, barBottomPx - 12.0 * dpr);
            float exitFade = 1.0 - smoothstep(exitStart, barBottomPx - 0.5 * dpr, fragPx.y);
            atten = barDim * exitFade;
        }
    }

    if (uApplyAtten > 0.5 && atten <= 0.001) {
        fragColor = vec4(uCanvasColor, 1.0);
        return;
    }

    if (blurPx < 0.35) {
        vec4 sharp = texture(uInput, uv);
        fragColor = vec4(mix(uCanvasColor, sharp.rgb, atten), 1.0);
        return;
    }

    vec3 accum = texture(uInput, uv).rgb;
    vec3 blurred;
    if (!useLightKernel) {
        // Original tap order with precomputed float32 Gaussian weights.
        vec2 stepVec = uAxis * (blurPx * (1.0 / 7.0));
        accum += softPair(fragPx, stepVec, invSize, safeSize) * 0.9434958696;
        accum += softPair(fragPx, stepVec * 2.0, invSize, safeSize) * 0.7924284339;
        accum += softPair(fragPx, stepVec * 3.0, invSize, safeSize) * 0.5924614668;
        accum += softPair(fragPx, stepVec * 4.0, invSize, safeSize) * 0.3943122029;
        accum += softPair(fragPx, stepVec * 5.0, invSize, safeSize) * 0.2336148322;
        accum += softPair(fragPx, stepVec * 6.0, invSize, safeSize) * 0.1232084334;
        accum += softPair(fragPx, stepVec * 7.0, invSize, safeSize) * 0.05784432590;
        blurred = accum * kMainInverseWeightSum;
    } else {
        // Moment-matched approximation: merge the weights of (1,2), (3,4)
        // and (5,6) at their weighted offsets. Keep the outermost tap to
        // avoid a hard cutoff. This is not an exact bilinear substitution
        // for large radii, where neighboring taps are more than a texel apart.
        vec2 span = uAxis * blurPx;
        accum += softPair(fragPx, span * 0.20806970, invSize, safeSize) * 1.73592434;
        accum += softPair(fragPx, span * 0.48565677, invSize, safeSize) * 0.98677372;
        accum += softPair(fragPx, span * 0.76361324, invSize, safeSize) * 0.35682327;
        accum += softPair(fragPx, span, invSize, safeSize) * 0.05784432;
        blurred = accum / 7.27473131;
    }

    vec3 outRgb = mix(uCanvasColor, blurred, atten);
    if (uApplyAtten > 0.5) {
        float ign = fract(52.9829189 * fract(dot(fragPx, vec2(0.06711056, 0.00583715))));
        outRgb += (ign - 0.5) * (1.8 / 255.0);
    }
    fragColor = vec4(clamp(outRgb, 0.0, 1.0), 1.0);
}
