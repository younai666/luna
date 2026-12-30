#version 460 core

#include <flutter/runtime_effect.glsl>


uniform vec2 uSize;
uniform float uDpr;
uniform float uInvDpr;
uniform vec2 uTouchPx;
uniform vec4 uBarRectPx;
uniform vec4 uMenuRectPx;
uniform vec2 uRadiiPx;
uniform vec4 uMorph;
uniform vec4 uTouchParams;
uniform vec4 uFrostTint;
uniform vec4 uRefractRim;
uniform vec4 uLightDirs;
uniform vec4 uSpecCurves;
uniform vec4 uToneParams;
uniform float uOverlayStyle;

uniform sampler2D uBackdrop;

out vec4 fragColor;

const float kLog2E = 1.44269504;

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

void main() {
    vec2 fragPx = FlutterFragCoord().xy;
    vec2 safeSize = max(uSize, vec2(1.0));
    vec2 invSize = 1.0 / safeSize;
    vec2 uv = fragPx * invSize;

    float dpr = max(uDpr, 1.0);
    vec2 barHalf = uBarRectPx.zw;
    float barR = uRadiiPx.x;
    vec2 barDelta = fragPx - uBarRectPx.xy;
    float dBar = sdRoundedBox(barDelta, barHalf, barR);

    bool hasMenu = uMorph.x > 0.001;
    vec2 menuHalf = vec2(1.0);
    float menuR = 1.0;
    vec2 menuDelta = vec2(0.0);
    float dMenu = 100000.0;
    float d = dBar;

    if (hasMenu) {
        menuHalf = uMenuRectPx.zw;
        menuR = uRadiiPx.y;
        menuDelta = fragPx - uMenuRectPx.xy;
        dMenu = sdRoundedBox(menuDelta, menuHalf, menuR);
        d = sminCubic(dBar, dMenu, uMorph.y);
    }

    float mask = 1.0 - smoothstep(-0.85, 0.85, d);
    if (mask <= 0.0005) {
        fragColor = texture(uBackdrop, uv);
        return;
    }

    float edgeDp = max(-d, 0.0) * uInvDpr;
    float frostStrength = uFrostTint.x;
    bool clearOverlay = uOverlayStyle > 1.5;

    float menuWeight = !hasMenu
        ? 0.0
        : smoothstep(-10.0 * dpr, 10.0 * dpr, dBar - dMenu) * uMorph.x;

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

    float neckBand = 0.0;
    if (uMorph.w > 0.5) {
        float diff = abs(dBar - dMenu);
        float blendProx = clamp(1.0 - diff / max(uMorph.y * 1.15, 1.0), 0.0, 1.0);
        neckBand = blendProx * blendProx * uMorph.z;
    }

    float minHalfDp = min(localHalf.x, localHalf.y) * uInvDpr;
    float bezelDp = clamp(minHalfDp * 0.64, 10.5, 18.0);
    float b = clamp(edgeDp / bezelDp, 0.0, 1.0);
    float oneMinusB = 1.0 - b;
    float bezelSlope = oneMinusB * oneMinusB * (0.32 + 0.68 * oneMinusB);

    vec2 touchLensDp = vec2(0.0);
    float touchAura = 0.0;
    if (uTouchParams.w > 0.5) {
        vec2 toTouchDp = (fragPx - uTouchPx) * uInvDpr;
        float tDist = length(toTouchDp);
        vec2 tDir = toTouchDp / max(tDist, 0.001);
        float auraDist = tDist * (1.0 / 68.0);
        touchAura = exp2(-(auraDist * auraDist) * kLog2E);
        if (uTouchParams.x > 0.0052) {
            float dimple = tDist * 0.11 * exp2(-(tDist * tDist) * (kLog2E / 620.0));
            touchLensDp += tDir * (dimple * uTouchParams.x);
        }
        if (uTouchParams.y > 0.0026) {
            float wave = sin(tDist * 0.25 - uToneParams.y) * exp2(-tDist * (0.032 * kLog2E));
            touchLensDp += tDir * (wave * uTouchParams.y);
        }
    }

    float bezelRefractDp = uRefractRim.x + 3.8 * neckBand;
    float refractionScale = clearOverlay ? 0.34 * smoothstep(0.0, 3.0, edgeDp) : 1.0;
    vec2 refractDispPx = (
        -n2 * (bezelSlope * bezelRefractDp) -
        normPos * uRefractRim.y +
        touchLensDp
    ) * (dpr * refractionScale);

    float ign = fract(52.9829189 * fract(dot(fragPx, vec2(0.06711056, 0.00583715))));
    float dither = (ign - 0.5) * (2.0 / 255.0);

    vec2 sampleUv = clamp(fragPx + refractDispPx, vec2(0.5), safeSize - vec2(0.5)) * invSize;
    vec3 refracted;
    if (frostStrength <= 0.01) {
        refracted = texture(uBackdrop, sampleUv).rgb;
    } else {
        float frostRadiusPx = uFrostTint.y * (0.35 + 0.65 * b);
        vec2 uvInner = vec2(frostRadiusPx * 0.52) * invSize;
        vec2 uvOuter = vec2(frostRadiusPx * 0.70710678) * invSize;
        refracted = texture(uBackdrop, sampleUv).rgb * 0.24;
        refracted += (
            texture(uBackdrop, sampleUv + vec2( uvInner.x, 0.0)).rgb +
            texture(uBackdrop, sampleUv + vec2(-uvInner.x, 0.0)).rgb +
            texture(uBackdrop, sampleUv + vec2(0.0,  uvInner.y)).rgb +
            texture(uBackdrop, sampleUv + vec2(0.0, -uvInner.y)).rgb
        ) * 0.12;
        refracted += (
            texture(uBackdrop, sampleUv + vec2( uvOuter.x,  uvOuter.y)).rgb +
            texture(uBackdrop, sampleUv + vec2(-uvOuter.x,  uvOuter.y)).rgb +
            texture(uBackdrop, sampleUv + vec2( uvOuter.x, -uvOuter.y)).rgb +
            texture(uBackdrop, sampleUv + vec2(-uvOuter.x, -uvOuter.y)).rgb
        ) * 0.07;
    }

    float dispFactor = clamp(bezelSlope + 0.55 * neckBand, 0.0, 1.0);
    if (frostStrength > 0.01 && dispFactor > 0.05) {
        vec2 dispUv = refractDispPx * (0.17 * dispFactor) * invSize;
        float rDisp = texture(uBackdrop, sampleUv - dispUv).r;
        float bDisp = texture(uBackdrop, sampleUv + dispUv).b;
        float dispBlend = clamp(dispFactor * 0.72, 0.0, 0.72);
        refracted.r = mix(refracted.r, rDisp, dispBlend);
        refracted.b = mix(refracted.b, bDisp, dispBlend);
    }

    float envLuma = dot(refracted, vec3(0.2126, 0.7152, 0.0722));
    float lumaGate = smoothstep(0.10, 0.30, envLuma);
    float satBoost = mix(1.0, 1.18, lumaGate);
    float gainBoost = mix(1.0, 1.06, lumaGate);
    vec3 vibrantRefract = mix(vec3(envLuma), refracted, satBoost) * gainBoost;

    bool lightTone = uToneParams.z > 0.5;
    vec3 glassColor;
    if (clearOverlay) {
        if (lightTone) {
            glassColor = mix(refracted, vec3(1.0), 0.58);
        } else {
            float brightness = sqrt(dot(refracted * refracted, vec3(0.2126, 0.7152, 0.0722)));
            float shoulder = sminCubic(brightness, 0.34, 0.10);
            glassColor = refracted * mix(1.0, shoulder / max(brightness, 0.001), 0.82);
        }
    } else if (lightTone) {
        float tint = mix(0.64, uFrostTint.w,
                         smoothstep(0.08, 0.72, envLuma));
        if (uOverlayStyle > 0.5) {
            tint = max(tint, 0.46);
        }
        glassColor = mix(vibrantRefract, vec3(1.0), tint);
    } else {
        float isNearBlack = 1.0 - smoothstep(0.008, 0.055, envLuma);
        vec3 pureCrystalLift = clamp(vibrantRefract * 0.90 + vec3(0.052), vec3(0.0), vec3(1.0));
        vec3 obsidianBase = vec3(0.050, 0.050, 0.050);
        vec3 targetGlassTint = mix(pureCrystalLift, obsidianBase, isNearBlack);
        glassColor = mix(vibrantRefract, targetGlassTint, uFrostTint.z);
        if (uToneParams.z < -0.5) {
            glassColor = mix(glassColor, vec3(0.09, 0.098, 0.126), 0.87);
        }
        if (uOverlayStyle > 0.5) {
            float brightness = dot(glassColor * glassColor, vec3(0.2126, 0.7152, 0.0722));
            glassColor *= sqrt(0.17 / max(0.17, brightness));
        }
    }

    float lipCenterDp = 0.55;
    float lipHalfWidthDp = 0.45;
    float oDist = (edgeDp - lipCenterDp) * (1.0 / lipHalfWidthDp);
    float outerLip = exp2(-(oDist * oDist) * kLog2E);

    float envWeight = clamp(envLuma * 2.4, 0.0, 1.0);
    // Keep sub-threshold nonzero values because they can move a dithered channel
    if (outerLip > 0.0) {
        float keyAlign = max(dot(n2, uLightDirs.xy), 0.0);
        float rimScale = uRefractRim.z;
        float bounceAlign = max(dot(n2, uLightDirs.zw), 0.0);

        float absNx = abs(n2.x);
        float curvedArcWeight = 0.14 + 0.86 * pow(absNx, 0.92);

        float aspectScale = localHalf.x / max(localHalf.y, 1.0);
        float angle = atan(localDelta.y * aspectScale, localDelta.x);
        float cosGlint = cos(angle + uSpecCurves.w);
        float ga = 0.5 + 0.5 * cosGlint;
        float ga2 = ga * ga;
        float ga4 = ga2 * ga2;
        float slowGlintA = ga4 * ga4 * ga2;
        float gb = 1.0 - ga;
        float gb2 = gb * gb;
        float gb4 = gb2 * gb2;
        float slowGlintB = gb4 * gb4 * gb2;

        float cardDamp = 0.72;

        float keySpec = (keyAlign > 0.001)
            ? (pow(keyAlign, uSpecCurves.x) * 0.42 + pow(keyAlign, uSpecCurves.y) * 0.34)
                * curvedArcWeight * cardDamp
            : 0.0;
        float bounceSpec = (bounceAlign > 0.001)
            ? (pow(bounceAlign, uSpecCurves.z) * 0.22 + pow(bounceAlign, 11.0) * 0.14)
                * curvedArcWeight * cardDamp
            : 0.0;
        float endCapSheen = (absNx > 0.001)
            ? pow(absNx, 3.2) * 0.09
            : 0.0;

        float outerSpec = (
            uRefractRim.w +
            keySpec +
            bounceSpec +
            endCapSheen * (0.65 + 0.35 * (slowGlintA + slowGlintB)) +
            (slowGlintA * 0.08 + slowGlintB * 0.03) * curvedArcWeight
        ) * rimScale + neckBand * 0.24;

        float specScalar = outerLip * outerSpec;
        vec3 rimLightTint = mix(
            vec3(0.96, 0.96, 0.96),
            clamp(vibrantRefract * 1.45 + vec3(0.42), vec3(0.0), vec3(1.25)),
            0.48 * envWeight
        );
        glassColor += rimLightTint * specScalar * uToneParams.x;
        if (lightTone) {
            glassColor *= 1.0 - 0.09 * outerLip * (1.0 - keyAlign) * rimScale;
        }
    }

    if (neckBand > 0.001) {
        glassColor += mix(vec3(0.08), vibrantRefract * 0.32 + vec3(0.06), envWeight) *
            neckBand * 0.48;
    }

    if (uToneParams.w > 0.5 || uTouchParams.x > 0.0052) {
        float touchSpec = touchAura * (outerLip * 0.36 + 0.020) * uTouchParams.z;
        glassColor += vec3(0.96, 0.96, 0.96) * touchSpec;
    }

    vec3 finalGlass = clamp(glassColor + dither, 0.0, 1.0);
    vec4 glass = vec4(finalGlass, 1.0);
    fragColor = mask >= 1.0 ? glass : mix(texture(uBackdrop, uv), glass, mask);
}
