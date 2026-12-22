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
  if (d > 1.0) {
    fragColor = vec4(0.0);
    return;
  }
  float t = uTime;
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

  // The eye: a burning almond of fire with a black slit, flames licking
  // out from it, seen through the smoke. It opens with uEye.
  if (uEye > 0.001) {
    float open = smoothstep(0.0, 1.0, uEye);
    vec2 e = lens * vec2(1.3, 1.3);
    e.y += 0.02 * sin(1.7 * t);
    float lid = 0.36 * open * (1.0 - e.x * e.x / 0.80);       // half-height of the almond
    float ang = atan(e.y, e.x);
    float rr = length(e * vec2(1.0, 1.7));
    float fl = fbm(vec2(ang * 3.0, rr * 5.0 - t * 2.2));
    float fl2 = fbm(vec2(ang * 6.0 + 3.0, rr * 3.0 - t * 3.0));
    float inside = smoothstep(0.06, -0.04, abs(e.y) - lid) * smoothstep(0.92, 0.80, abs(e.x));
    // flames around the almond, stronger at its tips
    float out1 = max(abs(e.y) - lid, 0.0);
    float halo = exp(-out1 * 9.0) * smoothstep(1.0, 0.3, abs(e.x)) * (0.35 + fl2) * open;
    // the slit: narrow, a little wider in the middle, breathing
    float sw = (0.075 + 0.015 * sin(1.3 * t)) * (1.0 - 0.6 * abs(e.y) / max(lid, 0.05));
    float pupil = smoothstep(sw, sw * 0.35, abs(e.x + 0.01 * sin(0.8 * t))) * smoothstep(lid + 0.04, lid * 0.5, abs(e.y));
    vec3 deep = vec3(0.85, 0.18, 0.01);
    vec3 hot = vec3(1.0, 0.72, 0.28);
    // fire streams toward the slit
    float streak = fbm(vec2(e.x * 9.0 - sign(e.x) * t * 1.5, e.y * 2.5));
    vec3 fire = mix(deep, hot, clamp(fl * 0.9 + streak * 0.6 - 0.3, 0.0, 1.0));
    vec3 eye = fire * inside * (0.55 + 0.9 * fl) + deep * halo * 0.9;
    eye += hot * inside * smoothstep(sw * 3.0, sw * 1.2, abs(e.x)) * 0.45;  // white-hot round the slit
    eye *= 1.0 - 0.985 * pupil;
    eye *= 1.0 - 0.45 * wisps;                                      // smoke still drifts across
    col = mix(col, col * 0.35 + eye * 1.25, open);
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
