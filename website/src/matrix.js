// The physical copper, moving signal and editor share one coordinate system.
// These stylized routes illustrate the switch matrix, not a fabrication layout.
import { keys } from './layout.js'
const profile = [
  [-3.68, 1.67, 0.25],
  [-3.57, 1.92, 0.2],
  [-1.85, 1.92, 0.15],
  [-1.37, 2.12, 0.18],
  [-0.23, 2.26, 0.25],
  [0.38, 2.26, 0.18],
  [1.68, 2.14, 0.15],
  [3.67, 2.14, 0.35],
  [3.67, -2.61, 0.25],
  [2.65, -3.22, 0.3],
  [1.45, -2.53, 0.2],
  [0.3, -2.39, 0.11],
  [-0.18, -2.39, 0.18],
  [-0.64, -1.7, 0.18],
  [-3.68, -1.7, 0.29],
]
// Round corners by interpolating between neighboring points with Bezier segments.
export function outline(path, side) {
  const scale = -side
  const part = (current, other, r) => {
    const [x, y] = current
    const l = Math.hypot(other[0] - x, other[1] - y)
    const t = Math.min(0.48, r / l)
    return [scale * (x + (other[0] - x) * t), y + (other[1] - y) * t]
  }
  profile.forEach((v, i) => {
    const a = part(v, profile.at(i - 1), v[2]),
      b = part(v, profile[(i + 1) % profile.length], v[2])
    if (i === 0) path.moveTo(...a)
    else path.lineTo(...a)
    path.quadraticCurveTo(v[0] * scale, v[1], ...b)
  })
  path.closePath()
}

export function route(k) {
  const d = -k.side,
    x = k.x * d,
    y = k.y
  const channel = k.thumb ? -0.97 - k.c * 0.081 : 1.055 - k.row + 0.057 * k.c
  const pinX = k.thumb ? 2.74 : 2.79
  return [
    [x, y],
    [x + 0.22, y],
    [x + 0.36, y - 0.14],
    [x + 0.36, channel - 0.13],
    [x + 0.49, channel],
    [2.4, channel],
    [2.57, channel + 0.17],
    [pinX, channel + 0.17],
  ].map(([u, v]) => [d * u, v])
}
export function line(ctx, points) {
  ctx.beginPath()
  points.forEach(([x, y]) => ctx.lineTo(x, y))
  ctx.stroke()
}
export function drawPCB(c, side) {
  const d = -side
  function pad(x, y, r, fill, inner = 0) {
    c.fillStyle = fill
    c.beginPath()
    c.arc(x, y, r, 0, Math.PI * 2)
    c.fill()
    if (inner) pad(x, y, inner, '#080c18')
  }
  function block(x, y, w, h, color, r = 0.014) {
    c.beginPath()
    c.roundRect(x - w / 2, y - h / 2, w, h, r)
    c.fillStyle = color
    c.fill()
  }
  c.save()
  c.beginPath()
  outline(c, side)
  c.clip()
  const bg = c.createLinearGradient(-3.7, 2, 3.7, -2.7)
  bg.addColorStop(0, '#274c60')
  bg.addColorStop(0.58, '#142d40')
  bg.addColorStop(1, '#243959')
  c.fillStyle = bg
  c.fillRect(-4, -4, 8, 8)
  c.lineWidth = 0.065
  c.strokeStyle = '#6ab2c2'
  c.stroke()
  const half = keys.filter((k) => k.side === side)
  const gold = '#ecc884',
    via = '#81c6cc'
  for (let n = 0; n < 6; n++) {
    const x = (n - 3) * d
    c.strokeStyle = '#39687c'
    c.lineWidth = 0.023
    for (let i = 0; i < 4; i++) {
      const a = x + (0.38 + 0.055 * i) * d
      line(c, [
        [a, -1.29],
        [a, 1.35],
        [a + 0.35 * d, 1.7],
        [d * 2.35, 1.7],
        [d * 2.67, 1.38],
      ])
      pad(a, -1.29, 0.032, via, 0.017)
    }
  }
  for (const k of half) {
    c.strokeStyle = k.thumb ? '#9c91d4' : '#60a3b5'
    c.lineWidth = 0.024
    line(c, route(k))
    const { x, y } = k
    c.save()
    c.translate(x, y)
    c.rotate(k.angle)
    c.strokeStyle = '#7597b3'
    c.lineWidth = 0.012
    c.beginPath()
    c.roundRect(-0.345, -0.334, 0.69, 0.668, 0.05)
    c.stroke()
    pad(0, 0, 0.134, '#79adb4', 0.105)
    pad(-0.238, 0, 0.055, via, 0.036)
    pad(0.238, 0, 0.055, via, 0.036)
    pad(-0.12, 0.211, 0.066, gold, 0.038)
    pad(0.184, 0.164, 0.066, gold, 0.038)
    block(-0.1, -0.221, 0.338, 0.086, gold)
    block(-0.1, -0.221, 0.203, 0.115, '#101722')
    block(-0.164, -0.221, 0.028, 0.093, '#f3efe0')
    block(0.22, -0.206, 0.081, 0.13, '#c7e4f2')
    c.scale(1, -1)
    c.fillStyle = '#badbe8'
    c.font = 'bold 0.09px monospace'
    c.fillText('S' + String(k.i + 1).padStart(2, '0'), -0.125, -0.382)
    c.restore()
  }
  for (const [x, y] of [
    [-3.45, -1.54],
    [2.79, 1.79],
    [3.38, 1.79],
    [3.35, -1.14],
    [0.04, -2.27],
  ])
    pad(x * d, y, 0.116, gold, 0.068)
  const x = d * 3.06
  block(x, 0.286, 0.88, 2.53, '#42627d', 0.062)
  block(x, 0.286, 0.84, 2.48, '#11182f', 0.06)
  for (let j = 0; j < 16; j++) {
    const y = 1.38 - j * 0.148
    for (const dir of [-1, 1]) {
      const tx = x + dir * 0.344
      block(tx, y, 0.15, 0.062, gold)
      pad(tx, y, 0.04, gold, 0.017)
      if (j < 5 || j > 10) block(x + dir * 0.145, y, 0.18, 0.052, j % 2 ? '#a2b3de' : '#535676')
    }
  }
  block(x, 0.29, 0.585, 0.79, '#303154', 0.055)
  block(x, 0.29, 0.494, 0.7, '#0c1022')
  pad(x, 0.29, 0.098, '#bb9af7', 0.054)
  c.save()
  c.scale(1, -1)
  c.textAlign = 'center'
  c.font = 'bold 0.13px monospace'
  c.fillStyle = '#eee6fc'
  c.fillText('ALI', x, -0.065)
  c.restore()
  c.restore()
}
