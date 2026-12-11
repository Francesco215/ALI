import { keys } from './layout.js'

// Mirror the two halves of the demo Corne around its centerline.
// One unit is one key pitch. The thumb keys retain their individual rotations.
export const wingAngle = 25
const left = keys.filter((k) => k.side < 0)
export function wings(deg = wingAngle) {
  const turn = (deg * Math.PI) / 180
  const group = left.map((k) => ({
    x: k.x * Math.cos(turn) + k.y * Math.sin(turn),
    y: k.x * Math.sin(turn) - k.y * Math.cos(turn),
    angle: turn - k.angle,
    h: k.h,
    i: k.i,
  }))
  const dx = Math.max(
    ...group.map((k) => k.x + 0.52 * (Math.abs(Math.cos(k.angle)) + Math.abs(Math.sin(k.angle)) * k.h)),
  )
  const mid = (Math.min(...group.map((k) => k.y)) + Math.max(...group.map((k) => k.y))) / 2
  return [1, -1].flatMap((side) =>
    group.map((k) => ({
      x: (k.x - dx) * side,
      y: k.y - mid,
      angle: k.angle * side,
      h: k.h - 0.15,
      w: 0.85,
      i: side > 0 ? k.i : k.i < 36 ? 12 * Math.floor(k.i / 12) + 11 - (k.i % 12) : 77 - k.i,
    })),
  )
}
export const mark = wings()
export function paintKey(c, key) {
  c.translate(key.x, key.y)
  c.rotate(key.angle)
  c.beginPath()
  c.roundRect(-key.w / 2, -key.h / 2, key.w, key.h, 0.12)
  c.fill()
}
