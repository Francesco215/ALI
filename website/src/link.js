// The same signal that arrived at the controller on the PCB now lives between
// the two halves of the TUI. Keep special keys as labels if they are aliases.
import { ease, clamp } from './layout.js'
const mark = document.querySelector('.brand img')
function binding(tap, hold) {
  const num = { Lower: 1, Raise: 2 }[hold]
  if (tap === '▽') return '&trans'
  if (tap.startsWith('MO ')) return '&mo ' + tap.at(-1)
  if (hold && !num) return hold + ' + ' + tap
  const code =
    {
      BACKSPACE: 'BSPC',
      LSHFT: 'LSHFT',
      '←': 'LEFT',
      '↑': 'UP',
      '→': 'RIGHT',
      '↓': 'DOWN',
      '−': 'MINUS',
      ',': 'COMMA',
      '.': 'DOT',
      ';': 'SEMI',
      "'": 'SQT',
      '/': 'FSLH',
      '<': 'LT',
    }[tap] || tap
  if (!/^[A-Z]+[0-9]*$/.test(code) && !/^\d$/.test(code)) return tap
  return (num ? '&lt ' + num + ' ' : '&kp ') + (/^\d$/.test(code) ? 'N' + code : code)
}

export function link(c, pose, trace, phase, key, source, tap, hold, layer, down) {
  const { w, h, cx, cy, size: s, t, compact } = pose
  const enter = ease(2.18, 2.88, t) - ease(3.12, 3.41, t)
  if (!enter) return
  const bright = '#9ece6a'
  const drawing = ease(2.21, 2.48, t) - ease(2.7, 2.94, t) + ease(3.05, 3.15, t) - ease(3.19, 3.4, t)
  c.save()
  if (drawing > 0.001) {
    // Split two packets at the controller. They draw both rails of the window.
    const inset = compact ? 0.025 * w : 0.0415 * w
    const top = compact ? h * 0.033 : 0.23 * h,
      bottom = compact ? h * 0.967 : h * 0.88
    const f = clamp(enter * 1.35)
    for (const side of [-1, 1]) {
      const x = side < 0 ? inset : w - inset
      const path = [
        [cx + side * s * 0.72, cy - s * 0.69],
        [cx + side * s * 0.37, cy - s * 0.69],
        [cx, cy - s * 1.06],
        [cx, top],
        [x - side * 8, top],
        [x, top + 8],
        [x, bottom - 8],
        [x - side * 8, bottom],
        [cx, bottom],
      ]
      c.globalAlpha = drawing
      trace(c, path, f, side < 0 ? '#84c1ff' : '#7aa2f7', 1.8)
      trace(c, path, phase, side < 0 ? '#76efff' : '#7dcfff', 1.1)
    }
  }
  const visible = ease(0.28, 0.99, enter)
  if (visible > 0.001) {
    const small = compact && h / s > 11.45
    const width = Math.min(s * 1.12, 96)
    const center = cy - s * 1.05
    c.globalAlpha = visible * 0.95
    if (mark.complete && mark.naturalWidth > 0)
      c.drawImage(mark, cx - width / 2, center - width * 0.25, width, width * 0.5)
    const label = binding(tap, hold)
    const font = Math.min(19, small ? Math.min(w / 27, 14) : (s * 2.15) / Math.max(7, label.length * 0.615))
    c.textAlign = 'center'
    c.textBaseline = 'middle'
    c.font = '600 ' + font + 'px "JetBrains Mono Variable",monospace'
    const y = small ? Math.min(h * 0.836, cy + s * 3.48 + font) : cy - s * 0.43
    const xEnd = cx + key.side * s * 0.13
    const [x0, y0] = source
    const y1 = cy + s * 0.37
    // Route the trace under the HTML keycaps through the center gap.
    const start = [x0, y0]
    const path = key.thumb
      ? [start, [xEnd + key.side * s * 0.21, y0], [xEnd, y0 - 0.21 * s], [xEnd, y1]]
      : [
          start,
          [xEnd + key.side * s * 0.76, y0],
          [xEnd + key.side * s * 0.46, y0 + (y0 > y1 ? -1 : 1) * s * 0.3],
          [xEnd + key.side * s * 0.46, y1],
          [xEnd, y1],
        ]
    path.push([cx, y1 - 0.16 * s], [cx, cy - 0.075 * s])
    c.globalAlpha = visible * (down ? 1 : 0.74)
    trace(c, path, phase, down ? '#b8ff84' : '#9ece6a', Math.min(2, s * 0.034))
    c.globalAlpha = visible
    c.fillStyle = down ? '#d1ffb3' : bright
    c.fillText(label, cx, y)
    if (small) {
      c.font = '520 ' + font + 'px "JetBrains Mono Variable",monospace'
      c.fillStyle = '#9aa5ce'
      c.fillText('SW' + String(key.i + 1).padStart(2, '0') + '   /   ' + layer, cx, cy - s * 3.28)
    }
  }
  c.restore()
}
