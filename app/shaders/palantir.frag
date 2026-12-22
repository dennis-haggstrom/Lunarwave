#version 460 core
#include <flutter/runtime_effect.glsl>

// highp: on phones and TVs mediump is 16-bit, which turns the smoke blocky
// and then black as the time grows.
precision highp float;

// The film palantír: near-black glass full of churning smoke, with an ember burning deep inside.
uniform vec2 uCentre;   // orb centre in px
uniform float uRadius;  // orb radius in px
uniform float uTime;    // seconds
uniform vec3 uEmber;    // colour of the light inside
uniform float uFlare;   // 0..1 extra brightness
uniform float uEye;     // 0..1 the great eye showing through the smoke (tap the stone)

out vec4 fragColor;

float hash(vec2 p) {
  p = fract(p * vec2(123.34, 456.21));
  p += dot(p, p + 45.32);
  return fract(p.x * p.y);
}

float noise(vec2 p) {
  vec2 i = floor(p);
  vec2 f = fract(p);
  vec2 u = f * f * (3.0 - 2.0 * f);
  return mix(mix(hash(i), hash(i + vec2(1, 0)), u.x),
             mix(hash(i + vec2(0, 1)), hash(i + vec2(1, 1)), u.x), u.y);
}

float fbm(vec2 p) {
  float v = 0.0;
  float a = 0.5;
  mat2 m = mat2(1.6, 1.2, -1.2, 1.6);
  for (int i = 0; i < 5; i++) {
    v += a * noise(p);
    p = m * p;
    a *= 0.5;
  }
  return v;
}

mat2 rot(float a) {
  float s = sin(a);
  float c = cos(a);
  return mat2(c, -s, s, c);
}

void main() {
  vec2 uv = (FlutterFragCoord().xy - uCentre) / uRadius;
  float d = length(uv);
  float t = uTime;
  if (d > 1.0) {
    // Awake (the eye open): the stone stands in fire, flames rising off its
    // edge and licking upward. Otherwise nothing outside the glass.
    float open = smoothstep(0.0, 1.0, uEye);
    if (open < 0.001 || d > 1.6) {
      fragColor = vec4(0.0);
      return;
    }
    vec2 dir = uv / d;
    float out1 = d - 1.0;
    // tongues of flame: noise that rises (screen y grows downward) and
    // sways, so separate flames lick up and die away
    vec2 fp = vec2(uv.x * 3.5 + 0.4 * sin(t * 0.9 + uv.y * 3.0), uv.y * 2.2 + t * 2.4);
    float n = fbm(fp + 1.5 * vec2(fbm(fp * 0.8 - t * 0.2), fbm(fp * 0.6 + 3.1)));
    float n2 = fbm(dir * 2.0 + vec2(0.0, out1 * 4.0 + t * 1.2));
    float up = 0.55 + 0.65 * smoothstep(0.4, -0.9, dir.y);   // tall above, low below
    float reach = (0.05 + 0.85 * pow(n, 1.7) * (0.5 + n2)) * up * open;
    float flame = smoothstep(reach, 0.0, out1);
    flame *= 0.65 + 0.45 * n2;
    flame *= 0.85 + 0.15 * noise(vec2(t * 5.0, 2.0));
    float heat = clamp(1.0 - out1 / max(reach, 0.01), 0.0, 1.0);
    vec3 fc = mix(vec3(0.70, 0.12, 0.01), vec3(1.0, 0.68, 0.22), heat * heat);
    float a = clamp(flame * 0.85, 0.0, 1.0) * open;
    fragColor = vec4(fc * a, a);
    return;
  }
  float z = sqrt(1.0 - d * d);
  vec2 lens = uv * (0.7 + 0.3 * z); // looking into a sphere

  // Smoke: stretched along the diagonal and blown across the stone while the whole mass slowly
  // turns, the way the clouds churn in the film.
  vec2 p = rot(0.15 * t + 0.9 * (1.0 - d)) * lens;
  p = rot(-0.65) * p;
  p *= vec2(1.4, 3.2);
  vec2 q = vec2(fbm(p + vec2(0.0, 0.3 * t)), fbm(p + vec2(5.2, 1.3) - 0.25 * t));
  vec2 w = vec2(fbm(p + 3.0 * q + vec2(1.7, 9.2) + 0.18 * t),
                fbm(p + 3.0 * q + vec2(8.3, 2.8) - 0.15 * t));
  float f = fbm(p + 3.5 * w + vec2(0.4 * t, 0.0));
  float wisps = smoothstep(0.5, 0.85, f);              // pale streaky clouds
  float body = smoothstep(0.25, 0.75, fbm(p * 0.6 + 2.0 * q)); // darker smoke mass

  // the clouds catch light mostly on the upper-left side
  float lit = 0.35 + 0.65 * smoothstep(0.6, -0.7, dot(uv, vec2(0.75, 0.65)));
  vec3 smoke = vec3(0.50, 0.53, 0.68) * wisps * lit * (0.45 + 0.55 * w.x);
  smoke += vec3(0.10, 0.09, 0.13) * body;

  // The ember deep inside, a little below and left of centre, wandering and flickering through
  // the smoke.
  vec2 ec = vec2(-0.12 + 0.10 * sin(0.37 * t), 0.12 + 0.08 * sin(0.53 * t + 1.3));
  float ed = length((lens - ec) * vec2(1.0, 0.8));
  float flicker = 0.75 + 0.25 * noise(vec2(t * 3.0, 0.0));
  float flame = fbm(p * 1.3 + 4.0 * w - vec2(0.0, 0.6 * t));
  float ember = exp(-ed * ed * 7.0) * (0.12 + 0.75 * flame * flame) * flicker;
  ember += exp(-ed * ed * 45.0) * 0.7 * flame * flicker;
  ember *= 1.0 - 0.6 * wisps - 0.35 * body;          // smoke drifts in front of it
  ember *= 1.0 + 1.5 * uFlare;

  vec3 glass = vec3(0.018, 0.014, 0.022);
  vec3 col = glass + smoke * 0.85 + uEmber * ember;
  col += vec3(1.0, 0.95, 0.85) * pow(max(ember - 0.9, 0.0), 2.0) * 0.6; // hot core whitens

  // The eye: grows out of the ember and fills the stone behind the smoke:
  // streaks of fire swirling with the smoke round a tall slit that leans to
  // the right, its edges burning yellow, dark inside. Only light is added:
  // the stone stays as it is.
  if (uEye > 0.001) {
    float open = smoothstep(0.0, 1.0, uEye);
    vec2 c = mix(ec, vec2(0.0, 0.02), open);                  // from the ember to the middle
    vec2 e = lens - c;                                        // upright
    float r = length(e * vec2(1.0, 0.78));
    // fire streaks: the smoke's own swirl, so they move with it
    float streak = fbm(p * 1.6 + 2.5 * w + vec2(0.0, -0.4 * t));
    float streak2 = fbm(p * 3.1 - 1.5 * q + vec2(0.3 * t, 0.0));
    float fire = smoothstep(0.35, 0.85, streak) * (0.5 + 0.8 * streak2);
    float size = 0.30 + 0.38 * open;
    float body2 = smoothstep(size + 0.18, size * 0.2, r);      // the eye's glow, soft edged
    float ring = exp(-pow((r - size * 0.78) / 0.14, 2.0)) * 0.6;
    // the slit: tall and narrow
    float h = 0.52 * (0.5 + 0.5 * open);
    float yy = clamp(abs(e.y) / h, 0.0, 1.0);
    float sw = (0.05 + 0.008 * sin(1.1 * t)) * (1.0 - yy * yy);
    float dx = abs(e.x + 0.012 * sin(0.7 * t + e.y * 4.0));
    float slitIn = smoothstep(sw, sw * 0.4, dx) * step(abs(e.y), h);
    float edge = exp(-pow((dx - sw) / 0.03, 2.0)) * smoothstep(1.0, 0.2, yy);
    // the ring of fire round the slit: a tall oval, bright and ragged,
    // with dimmer fibres of fire running inward from it to the slit
    vec2 dir = e / max(length(e), 1e-4);
    vec2 al = e / (vec2(0.52, 0.56) * (0.6 + 0.4 * open));
    float alD = length(al);
    float rag = fbm(dir * 3.0 + vec2(0.0, t * 0.8)) - 0.5;   // ragged edge
    float almond = exp(-pow((alD - 1.0 - 0.10 * rag) / (0.14 + 0.08 * streak2), 2.0)) * (0.7 + 0.8 * fire);
    float fib = fbm(dir * 7.0 + vec2(alD * 1.4 - t * 0.35, 0.0));
    float irisFill = smoothstep(1.0, 0.12, alD) * (0.12 + 0.55 * fib * fib);
    // flames: tongues of fire licking outward from the almond, flickering
    // (direction as a point on a circle, not an angle: an angle jumps from
    // +pi to -pi straight above the eye, which drew a seam there)
    float tongue = fbm(dir * 1.6 + vec2(alD * 3.0 - t * 2.6, 0.0)) * fbm(dir * 3.4 + vec2(1.7, alD * 5.0 - t * 3.4) + 0.5 * q);
    float band = smoothstep(0.85, 1.05, alD) * smoothstep(2.1, 1.1, alD);
    float flames = smoothstep(0.18, 0.42, tongue * (1.6 - 0.55 * alD)) * band;
    float light = (body2 * (0.08 + 0.3 * fire) + almond * 1.6 + irisFill * 1.1) * 0.85;
    light *= 1.0 - 0.95 * slitIn;
    light *= 1.0 - 0.5 * wisps - 0.25 * body;                 // behind the smoke, like the ember
    float hot = edge * (0.8 + 0.5 * streak2) * (1.0 - 0.4 * wisps);
    light *= open * flicker;
    hot *= open * open;
    vec3 fireCol = mix(uEmber * 0.9, vec3(1.0, 0.55, 0.15), clamp(fire, 0.0, 1.0));
    flames *= open * flicker * (1.0 - 0.35 * wisps);
    col += fireCol * light * 0.8 + vec3(1.0, 0.82, 0.35) * hot * 0.9;
    col += mix(vec3(0.95, 0.30, 0.04), vec3(1.0, 0.72, 0.25), flames) * flames * 0.75;
    col *= 1.0 - 0.7 * slitIn * open * (1.0 - 0.6 * wisps);   // the slit is a hole in the fire
  }

  // Darker toward the edge of the glass, with a pale blue reflection along the lower left rim and
  // a soft sheen across the top that slides slowly.
  col *= 0.35 + 0.65 * smoothstep(1.0, 0.55, d);
  float rim = smoothstep(0.80, 0.97, d) * (1.0 - smoothstep(0.97, 1.0, d));
  float lowerLeft = smoothstep(0.2, 0.9, dot(normalize(uv + 1e-4), vec2(-0.75, 0.66)));
  col += vec3(0.35, 0.45, 0.6) * rim * lowerLeft * 0.55;
  vec2 sp = vec2(-0.30 + 0.08 * sin(0.21 * t), -0.62 + 0.04 * cos(0.17 * t));
  vec2 sv = rot(0.5) * (uv - sp);
  float sheen = exp(-dot(sv * vec2(2.2, 7.0), sv * vec2(2.2, 7.0)));
  col += vec3(0.75, 0.8, 0.95) * sheen * 0.22;

  float a = 1.0 - smoothstep(1.0 - 1.5 / uRadius, 1.0, d);
  fragColor = vec4(col * a, a);
}
