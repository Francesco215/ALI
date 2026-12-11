import { mix, ease, clamp } from './layout'

// Five camera marks. The first three numbers in each are screen x, screen y
// and width of one key pitch in CSS pixels. Left and right assemblies have
// their own translations and rotations in keyboard space.
export function camera(t, w, h, compact, px, py, intro, signal) {
  const handheld = Math.min(w / 17.72, h / 10.58)
  const desk = Math.min(w / 25.35, h / 8.32)
  const hero = compact ? handheld : desk
  const inspect = compact ? Math.min(w / 17.85, h / 11.9) : Math.min(w / 28.4, h / 10.12)
  const matrix = compact ? Math.min(w / 17.52, h / 8.3) : Math.min(w / 19.4, h / 9.18)
  const flat = compact
    ? Math.min(w / 17.75, h / 8.14)
    : Math.min(w / 18.7, (h * 0.65 - 8.6 * clamp(w * 0.0113, 13, 23)) / 4.95)
  const path = [
    [compact ? 0.5 : 0.663, compact ? 0.57 : 0.49, hero, -0.639, -0.11, 4.27, 1.12, -0.336, 0.157],
    [compact ? 0.5 : 0.617, compact ? 0.58 : 0.5, inspect, -1.07, -1.93, 4.19, 0.25, -0.237, 0.183],
    [0.5, compact ? 0.48 : 0.542, matrix, -0.17, 0.48, 4.18, 0, -0.045, 0.045],
    [0.5, compact ? 0.548 : 0.591, flat, 0, 0.49, 3.94, 0, 0, 0],
    [
      compact ? 0.5 : 0.321,
      compact ? 0.58 : 0.505,
      compact ? hero : Math.min(hero, w / 27.45),
      -0.73,
      -0.125,
      4.3,
      -1.06,
      -0.148,
      0.336,
    ],
  ]
  const stage = Math.min(3, Math.floor(t))
  const f = ease(0.05, stage === 3 ? 0.79 : 0.96, t - stage)
  const [u, v, size, tilt, y, x, split, l, r] = path[stage].map((a, i) => mix(a, path[stage + 1][i], f))
  const open = ease(0.015, 0.94, t) - ease(3.43, 3.96, t)
  const burst = ease(1.09, 1.84, t) - ease(3.12, 3.51, t)
  const draft = ease(2.07, 2.93, t) - ease(3.07, 3.53, t)
  const drift = 1 - ease(0.03, 0.93, t) + ease(3.3, 4, t)
  const spread = 1 - ease(0, 0.84, intro)
  const a = px * drift * 0.047
  const caseZ = -open * 0.52 - Math.pow(burst, 2) * 10
  const pose = {
    t,
    open,
    burst,
    draft,
    caseZ,
    size,
    w,
    h,
    compact,
    cx: w * u,
    cy: h * v,
    tilt: tilt + py * 0.069 * drift,
    y,
    pcb: mix(0.167, 1.01, open) - 0.93 * burst,
    gap: 1.04 * (1 - ease(0.34, 0.72, intro)) + 12 * ease(0.026, 0.85, t) - 12 * ease(3.57, 3.99, t),
    signal: signal <= 1 ? signal * 2.35 : (intro - 0.68) * 4.2,
    wire: ease(1.32, 1.98, t) - ease(2.75, 3.05, t),
    model: 1 - ease(2.34, 2.81, t) + ease(3.11, 3.42, t),
    editor: ease(2.55, 2.91, t) - ease(3.08, 3.42, t),
  }
  for (const s of [-1, 1]) {
    const angle = (s < 0 ? l : r) + a + s * spread * 0.083
    pose[s] = {
      x: s * (x + spread * 0.075),
      y: -s * (split + spread * 0.23),
      a: angle,
      cos: Math.cos(angle),
      sin: Math.sin(angle),
    }
  }
  return pose
}

export function project(pose, side, x, y, z) {
  const half = pose[side]
  const u = half.x + x * half.cos - y * half.sin
  const v = half.y + x * half.sin + y * half.cos
  return [
    pose.cx + u * pose.size,
    pose.cy - pose.size * (v * Math.cos(pose.tilt) - z * Math.sin(pose.tilt) + pose.y),
  ]
}

export function lift(pose, k, state, flip) {
  const { open, burst, t } = pose
  const seed = (Math.sin(k.i * 784.13) * 1000) % 1
  const delay = k.c * 0.027 + (3 - k.row) * 0.018
  const rise = ease(0.02 + delay, 0.88 + delay, t) - ease(3.35 + delay, 3.84 + delay, t)
  const scatter = ease(0.01 + delay, 0.87 + delay, burst)
  const leave = ease(0.16 + delay, 0.72 + delay, burst)
  state.dx =
    (k.x * 0.11 + k.side * 0.06) * rise + (k.side * (2.45 + k.row) + k.x * 0.96 + seed * 3) * scatter
  state.dy = k.y * 0.16 * rise + (k.y * 4 + seed * 6) * scatter
  state.z =
    0.505 -
    0.13 * state.depth +
    0.155 * flip +
    rise * (3.92 + 0.19 * seed + Math.abs(k.x) * 0.052) +
    scatter * (4 + seed * 3)
  state.rx = 0.12 * rise + scatter * (3.16 * seed)
  state.ry = 0.076 * rise * seed + scatter * (k.i % 2 === 0 ? 2 : -2)
  state.rz = 0.06 * seed * rise + scatter * (seed * 3)
  state.scale = 1 - ease(0.24, 1, leave)
  state.switchScale = ease(0.04, 0.4, open) * (1 - ease(0.155 + delay, 0.635 + delay, burst))
  state.switchZ = pose.pcb + open * (1.53 + seed * 0.052) - 0.18 * state.depth + scatter * (seed * 3 + 2)
}
