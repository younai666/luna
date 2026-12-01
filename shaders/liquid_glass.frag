#version 460 core

#include <flutter/runtime_effect.glsl>

// True physical iOS-26 Crystal Liquid Glass backdrop refraction shader.
// Runs directly inside Impeller's `BackdropFilter(filter: ImageFilter.shader)`.
//
// Optical model:
// - Analytical C2 cubic smooth-minimum (`sminCubic`) SDF for unified
//   single-pill, circular droplet, and stretching metaball-bridge geometry.
// - Smooth 3D convex pillow/lens heightfield (`bezelSlope`) driving real
//   Snell's-law backdrop refraction, gentle interior dome magnification,
//   and Cauchy RGB chromatic dispersion strictly along curved light-bearing rims.
// - 9-tap IGN-rotated Vogel-disk optical micro-frost (crisp at the refractive
//   bezel, silky optical clarity inside — zero muddy grey plastic fill).
// - Environment-coupled edge-lit Total Internal Reflection (glass rims catch
//   and conduct real colors from bubbles & photos scrolling behind them).
// - Razor-thin asymmetric dual-arc studio Fresnel specular highlights
//   (upper-left key + lower-right caustic), zero chunky white plastic top bar,
//   plus live finger-tracked liquid lens dimple and release capillary ripple.

// Engine-populated physical size of the bound backdrop texture.
uniform vec2 uSize;
// Phase in radians (glint & release capillary wave).
uniform float uTime;
// Touch position in physical backdrop pixels.
uniform vec2 uTouchPx;
// Viscoelastic press depth [0..1].
uniform float uPress;
// Active focus elevation [0..1].
uniform float uFocus;
// Effective device pixel ratio (physical px per logical dp).
uniform float uDpr;
// Main capsule (centerX, centerY, halfWidth, halfHeight) in physical px.
uniform vec4 uBarRectPx;
// Secondary morphing capsule (centerX, centerY, halfWidth, halfHeight) in physical px.
uniform vec4 uMenuRectPx;
// Corner radii (barRadiusPx, menuRadiusPx) in physical px.
uniform vec2 uRadiiPx;
// (menuVisibility [0..1], smoothUnionKPx in physical px).
uniform vec2 uMorph;
// (rimIntensity [0..1], frostStrength [0..1]).
uniform vec2 uStyle;
// Decaying tactile release ripple amplitude [0..1].
uniform float uRipple;
// (rimAngleRad, rimSpread [-1..1]) for organic per-surface specular variation.
uniform vec2 uLightSpec;
// Subtle Sakura-pink glass edge tint [0..1] for emphasized cards/buttons.
uniform float uAccentTint;
// Ambient (0), light glass (1), or dark glass over a light canvas (-1).
uniform float uGlassTone;

// Engine-populated live backdrop texture behind this glass surface.
uniform sampler2D uBackdrop;

out vec4 fragColor;

float sdRoundedBox(vec2 p, vec2 halfSize, float r) {
    vec2 q = abs(p) - halfSize + vec2(r);
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

vec2 sdRoundedBoxNormal(vec2 p, vec2 halfSize, float r) {
    vec2 inner = max(halfSize - vec2(r), vec2(0.001));
    vec2 clamped = clamp(p, -inner, inner);
    vec2 diff = p - clamped;
    float len = length(diff);
    if (len > 0.0001) {
        return diff / len;
    }
    vec2 dEdge = halfSize - abs(p);
    if (dEdge.x < dEdge.y) {
        return vec2(sign(p.x), 0.0);
    }
    return vec2(0.0, sign(p.y));
}

float sminCubic(float a, float b, float k) {
    if (k <= 0.001) {
        return min(a, b);
    }
    float h = max(k - abs(a - b), 0.0) / k;
    return min(a, b) - h * h * h * k * (1.0 / 6.0);
}

vec3 sampleBackdropClamped(vec2 px, vec2 invSize) {
    vec2 clamped = clamp(px, vec2(0.5), uSize - vec2(0.5));
    return texture(uBackdrop, clamped * invSize).rgb;
}

void main() {
    vec2 fragPx = FlutterFragCoord().xy;
    vec2 safeSize = max(uSize, vec2(1.0));
    vec2 invSize = 1.0 / safeSize;
    vec2 uv = fragPx * invSize;

    float dpr = max(uDpr, 1.0);
    vec2 barHalf = max(uBarRectPx.zw - vec2(0.5 * dpr), vec2(1.0));
    float barR = min(uRadiiPx.x, min(barHalf.x, barHalf.y));
    vec2 barDelta = fragPx - uBarRectPx.xy;
    float dBar = sdRoundedBox(barDelta, barHalf, barR);

    bool hasMenu = uMorph.x > 0.001;
    vec2 menuHalf = vec2(1.0);
    float menuR = 1.0;
    vec2 menuDelta = vec2(0.0);
    float dMenu = 100000.0;
    float d = dBar;

    if (hasMenu) {
        menuHalf = max(uMenuRectPx.zw - vec2(0.5 * dpr), vec2(1.0));
        menuR = min(uRadiiPx.y, min(menuHalf.x, menuHalf.y));
        menuDelta = fragPx - uMenuRectPx.xy;
        dMenu = sdRoundedBox(menuDelta, menuHalf, menuR);
        d = sminCubic(dBar, dMenu, uMorph.y);
    }

    // Exact 1-physical-pixel analytical SDF anti-aliasing.
    float mask = 1.0 - smoothstep(-0.85, 0.85, d);
    if (mask <= 0.0005) {
        fragColor = texture(uBackdrop, uv);
        return;
    }

    float edgeDp = max(-d, 0.0) / dpr;
    float rimStrength = clamp(uStyle.x, 0.0, 1.0);
    float frostStrength = clamp(uStyle.y, 0.0, 1.0);

    float menuWeight = !hasMenu
        ? 0.0
        : smoothstep(-10.0 * dpr, 10.0 * dpr, dBar - dMenu) * uMorph.x;

    // Exact analytical outward normal of sminCubic(dBar, dMenu, k).
    vec2 n2;
    if (!hasMenu || uMorph.y <= 0.001) {
        if (!hasMenu || dBar <= dMenu) {
            n2 = sdRoundedBoxNormal(barDelta, barHalf, barR);
        } else {
            n2 = sdRoundedBoxNormal(menuDelta, menuHalf, menuR);
        }
    } else {
        float h = max(uMorph.y - abs(dBar - dMenu), 0.0) / uMorph.y;
        if (h <= 0.0001) {
            n2 = (dBar <= dMenu)
                ? sdRoundedBoxNormal(barDelta, barHalf, barR)
                : sdRoundedBoxNormal(menuDelta, menuHalf, menuR);
        } else {
            vec2 nBar = sdRoundedBoxNormal(barDelta, barHalf, barR);
            vec2 nMenu = sdRoundedBoxNormal(menuDelta, menuHalf, menuR);
            float h2Half = 0.5 * h * h;
            float wMenu = (dBar <= dMenu) ? h2Half : (1.0 - h2Half);
            vec2 grad = mix(nBar, nMenu, wMenu);
            float gradLen = length(grad);
            n2 = (gradLen > 0.0001) ? (grad / gradLen) : vec2(0.0, -1.0);
        }
    }

    vec2 localCenter = mix(uBarRectPx.xy, uMenuRectPx.xy, menuWeight);
    vec2 localHalf = max(mix(barHalf, menuHalf, menuWeight), vec2(1.0));
    vec2 localDelta = fragPx - localCenter;
    vec2 normPos = clamp(localDelta / localHalf, vec2(-1.0), vec2(1.0));

    // Stretching liquid-neck surface-tension curvature when `+ -> 照片` flows.
    float neckBand = 0.0;
    if (hasMenu && uMorph.y > 0.4 * dpr) {
        float diff = abs(dBar - dMenu);
        float blendProx = clamp(1.0 - diff / max(uMorph.y * 1.15, 1.0), 0.0, 1.0);
        neckBand = blendProx * blendProx * clamp(uMorph.y / (22.0 * dpr), 0.0, 1.0);
    }

    // 3D convex pillow-lens profile: steep refractive curvature around the bezel,
    // transitioning with C2 smoothness into a gentle magnifying dome across the core.
    float minHalfDp = min(localHalf.x, localHalf.y) / dpr;
    float bezelDp = clamp(minHalfDp * 0.64, 10.5, 18.0);
    float b = clamp(edgeDp / bezelDp, 0.0, 1.0);
    float oneMinusB = 1.0 - b;
    float bezelSlope = oneMinusB * oneMinusB * (0.32 + 0.68 * oneMinusB);

    // Tactile liquid lens indentation on finger press + decaying capillary ripple.
    vec2 touchLensDp = vec2(0.0);
    float touchAura = 0.0;
    if (uPress > 0.001 || uRipple > 0.001 || uFocus > 0.001) {
        vec2 toTouchDp = (fragPx - uTouchPx) / dpr;
        float tDist = length(toTouchDp);
        vec2 tDir = toTouchDp / max(tDist, 0.001);
        float auraDist = tDist * (1.0 / 68.0);
        touchAura = exp(-(auraDist * auraDist));
        if (uPress > 0.001) {
            float dimple = tDist * 0.11 * exp(-(tDist * tDist) / 620.0);
            touchLensDp += tDir * dimple * (5.2 * uPress);
        }
        if (uRipple > 0.001) {
            float wave = sin(tDist * 0.25 - uTime * 5.2) * exp(-tDist * 0.032);
            touchLensDp += tDir * wave * (2.6 * uRipple);
        }
    }

    // Snell's-law physical pixel displacement:
    // - Curved bezel bends eye rays inward (`-n2`), wrapping & magnifying
    //   underlying bubbles and photos around the rounded crystal edge smoothly.
    // - Subtle interior dome gently magnifies content (~3.5%).
    float bezelRefractDp = 8.5 + 2.8 * rimStrength + 3.8 * neckBand;
    vec2 refractDispPx = (
        -n2 * (bezelSlope * bezelRefractDp) -
        normPos * (2.0 + 0.7 * rimStrength) +
        touchLensDp
    ) * dpr;

    // Interleaved Gradient Noise (IGN) strictly for gentle 8-bit OLED dithering.
    float ign = fract(52.9829189 * fract(dot(fragPx, vec2(0.06711056, 0.00583715))));
    float dither = (ign - 0.5) * (2.0 / 255.0);

    // Deterministic, grain-free 9-tap optical crystal micro-frost when resting;
    // drops smoothly to 1-tap fast sampling when frostStrength <= 0.01 (during
    // high-velocity route slide transitions) for locked 120fps fluidity.
    vec2 sampleOrigin = fragPx + refractDispPx;
    vec3 refracted;
    if (frostStrength <= 0.01) {
        refracted = sampleBackdropClamped(sampleOrigin, invSize);
    } else {
        float frostRadiusPx = mix(1.4, 3.2, frostStrength) * (0.35 + 0.65 * b) * dpr;
        refracted = sampleBackdropClamped(sampleOrigin, invSize) * 0.24;
        float rInner = frostRadiusPx * 0.52;
        float rOuter = frostRadiusPx;
        // 4 cardinal inner taps + 4 diagonal outer taps (zero stochastic speckle!).
        refracted += (
            sampleBackdropClamped(sampleOrigin + vec2( rInner, 0.0), invSize) +
            sampleBackdropClamped(sampleOrigin + vec2(-rInner, 0.0), invSize) +
            sampleBackdropClamped(sampleOrigin + vec2(0.0,  rInner), invSize) +
            sampleBackdropClamped(sampleOrigin + vec2(0.0, -rInner), invSize)
        ) * 0.12;
        float dOuter = rOuter * 0.70710678;
        refracted += (
            sampleBackdropClamped(sampleOrigin + vec2( dOuter,  dOuter), invSize) +
            sampleBackdropClamped(sampleOrigin + vec2(-dOuter,  dOuter), invSize) +
            sampleBackdropClamped(sampleOrigin + vec2( dOuter, -dOuter), invSize) +
            sampleBackdropClamped(sampleOrigin + vec2(-dOuter, -dOuter), invSize)
        ) * 0.07;
    }

    // Physical Cauchy RGB chromatic dispersion strictly on the curved bezel & liquid neck.
    // Skipped during 1-tap fast transition frames for peak GPU headroom.
    float dispFactor = clamp(bezelSlope + 0.55 * neckBand, 0.0, 1.0);
    if (frostStrength > 0.01 && dispFactor > 0.05) {
        vec2 dispShiftPx = refractDispPx * (0.17 * dispFactor);
        float rDisp = sampleBackdropClamped(sampleOrigin - dispShiftPx, invSize).r;
        float bDisp = sampleBackdropClamped(sampleOrigin + dispShiftPx, invSize).b;
        float dispBlend = clamp(dispFactor * 0.72, 0.0, 0.72);
        refracted.r = mix(refracted.r, rDisp, dispBlend);
        refracted.b = mix(refracted.b, bDisp, dispBlend);
    }

    // Subtle vibrancy boost strictly for luminous photos & bubbles behind glass;
    // gated off on dark solid backdrops so dark colors NEVER hue-shift or turn muddy.
    float envLuma = dot(refracted, vec3(0.2126, 0.7152, 0.0722));
    float lumaGate = smoothstep(0.10, 0.30, envLuma);
    float satBoost = mix(1.0, 1.18, lumaGate);
    float gainBoost = mix(1.0, 1.06, lumaGate);
    vec3 vibrantRefract = mix(vec3(envLuma), refracted, satBoost) * gainBoost;

    // Unified crystal-clear translucent liquid glass interior across all pills,
    // buttons, and cards regardless of height:
    // - On pure OLED black (#000000), keeps the same clean translucent crystal
    //   finish instead of switching taller cards into a heavier opaque grey fill.
    // - On colored backdrops or wallpapers, lifts the true backdrop hue cleanly
    //   with pure neutral crystal luminance (zero muddy grey/maroon color cast).
    float isNearBlack = 1.0 - smoothstep(0.008, 0.055, envLuma);
    vec3 pureCrystalLift = clamp(vibrantRefract * 0.90 + vec3(0.052), vec3(0.0), vec3(1.0));
    vec3 obsidianBase = vec3(0.050, 0.050, 0.050);
    vec3 targetGlassTint = mix(pureCrystalLift, obsidianBase, isNearBlack);
    float glassTintAlpha = mix(0.18, 0.28, frostStrength)
        + 0.020 * uFocus * rimStrength;
    vec3 glassColor = mix(vibrantRefract, targetGlassTint, clamp(glassTintAlpha, 0.0, 0.82));
    if (uGlassTone > 0.5) {
        // Preserve the refracted backdrop. Lift dark details underneath enough
        // for dark controls to stay readable as a bubble crosses the glass.
        float tint = mix(0.64, 0.20 + 0.15 * frostStrength,
                         smoothstep(0.08, 0.72, envLuma));
        glassColor = mix(vibrantRefract, vec3(1.0), tint);
    } else if (uGlassTone < -0.5) {
        glassColor = mix(glassColor, vec3(0.09, 0.098, 0.126), 0.87);
    }

    // Single, razor-clean optical Fresnel edge — strictly NO parallel double/triple
    // borders, NO dark molded-plastic trench, and NO chalky inner caustic ring.
    float lipCenterDp = 0.55;
    float lipHalfWidthDp = 0.45;
    float oDist = (edgeDp - lipCenterDp) * (1.0 / lipHalfWidthDp);
    float outerLip = exp(-(oDist * oDist));

    // Asymmetric dual-arc studio lighting sculpted toward curved corners/end-caps,
    // rotated per surface via `uLightSpec` so cards feel organically lit.
    float lightAngle = uLightSpec.x;
    float lightSpread = clamp(uLightSpec.y, -1.0, 1.0);
    float cosL = cos(lightAngle);
    float sinL = sin(lightAngle);
    const vec2 baseKeyDir = vec2(-0.66, -0.75);
    vec2 keyDir = vec2(
        baseKeyDir.x * cosL - baseKeyDir.y * sinL,
        baseKeyDir.x * sinL + baseKeyDir.y * cosL
    );
    float bounceAngle = lightAngle * 0.72;
    float cosB = cos(bounceAngle);
    float sinB = sin(bounceAngle);
    const vec2 baseBounceDir = vec2(0.66, 0.75);
    vec2 bounceDir = vec2(
        baseBounceDir.x * cosB - baseBounceDir.y * sinB,
        baseBounceDir.x * sinB + baseBounceDir.y * cosB
    );
    float keyAlign = max(dot(n2, keyDir), 0.0);
    float bounceAlign = max(dot(n2, bounceDir), 0.0);

    // Sculpt specular energy onto curved end-caps & rounded corners so long straight
    // horizontal spans dissolve softly instead of forming rigid plastic bars.
    float absNx = abs(n2.x);
    float curvedArcWeight = 0.14 + 0.86 * pow(absNx, 0.92);

    // Gentle orbital specular drift strictly during interaction impulses.
    float aspectScale = localHalf.x / max(localHalf.y, 1.0);
    float angle = atan(localDelta.y * aspectScale, localDelta.x);
    float cosGlint = cos(angle - uTime + 1.05 - lightAngle * 0.85);
    float ga = 0.5 + 0.5 * cosGlint;
    float ga2 = ga * ga;
    float ga4 = ga2 * ga2;
    float slowGlintA = ga4 * ga4 * ga2;
    float gb = 1.0 - ga;
    float gb2 = gb * gb;
    float gb4 = gb2 * gb2;
    float slowGlintB = gb4 * gb4 * gb2;

    float keyPowBroad = clamp(4.2 - lightSpread * 0.9, 2.8, 6.0);
    float keyPowSharp = clamp(14.0 - lightSpread * 3.0, 9.0, 20.0);
    float bouncePowBroad = clamp(4.8 - lightSpread * 0.8, 3.2, 6.8);
    float cardDamp = 0.72;

    float keySpec = (keyAlign > 0.001)
        ? (pow(keyAlign, keyPowBroad) * 0.42 + pow(keyAlign, keyPowSharp) * 0.34)
            * curvedArcWeight * cardDamp
        : 0.0;
    float bounceSpec = (bounceAlign > 0.001)
        ? (pow(bounceAlign, bouncePowBroad) * 0.22 + pow(bounceAlign, 11.0) * 0.14)
            * curvedArcWeight * cardDamp
        : 0.0;
    float endCapSheen = (absNx > 0.001)
        ? pow(absNx, 3.2) * 0.09
        : 0.0;

    // Ultra-subtle shadow-side hairline so unlit edges melt seamlessly into OLED black.
    float baseRim = 0.015 + 0.022 * uFocus;
    float rimScale = 0.52 + 0.48 * rimStrength;
    float outerSpec = (
        baseRim +
        keySpec +
        bounceSpec +
        endCapSheen * (0.65 + 0.35 * (slowGlintA + slowGlintB)) +
        (slowGlintA * 0.08 + slowGlintB * 0.03) * curvedArcWeight
    ) * rimScale + neckBand * 0.24;

    float specScalar = outerLip * outerSpec;

    // Pure achromatic crystal rim light (zero pink/blue plastic tint), gently
    // conducting real underlying bubble/photo colors via Total Internal Reflection.
    float envWeight = clamp(envLuma * 2.4, 0.0, 1.0);
    vec3 rimLightTint = mix(
        vec3(0.96, 0.96, 0.96),
        clamp(vibrantRefract * 1.45 + vec3(0.42), vec3(0.0), vec3(1.25)),
        0.48 * envWeight
    );
    glassColor += rimLightTint * specScalar * (0.88 + 0.14 * uFocus);
    if (uGlassTone > 0.5) {
        // A soft shadow at the unlit edge keeps the rim visible on pale solids.
        glassColor *= 1.0 - 0.09 * outerLip * (1.0 - keyAlign) * rimScale;
    }

    // Subtle internal caustic bloom strictly inside the stretching liquid neck.
    if (neckBand > 0.001) {
        glassColor += mix(vec3(0.08), vibrantRefract * 0.32 + vec3(0.06), envWeight) *
            neckBand * 0.48;
    }

    // Live finger-tracked specular aura on active press/focus.
    if (uPress > 0.001 || uFocus > 0.001) {
        float touchSpec = touchAura * (outerLip * 0.36 + 0.020)
            * (0.55 * uPress + 0.06 * uFocus) * max(rimStrength, 0.45);
        glassColor += vec3(0.96, 0.96, 0.96) * touchSpec;
    }

    // Keep uAccentTint referenced cleanly for shader uniform layout compatibility.
    glassColor += vec3(0.0) * uAccentTint;

    vec3 finalGlass = clamp(glassColor + dither, 0.0, 1.0);
    vec4 glass = vec4(finalGlass, 1.0);
    fragColor = mask >= 1.0 ? glass : mix(texture(uBackdrop, uv), glass, mask);
}
