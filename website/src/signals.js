import { clamp, ease, keys } from './layout'
import { project } from './motion'
import { route, line } from './matrix'
import { reduced } from './board'
import { link } from './link'

const lime = '#b6ee87',
  violet = '#ba9bff',
  blue = '#7cb5ff',
  cyan = '#79e9ed'
function dot(c, x, y, r, color) {
  c.beginPath()
  c.arc(x, y, r, 0, Math.PI * 2)
  c.fillStyle = color
  c.fill()
}
// Render a data packet at a distance along a trace, so speed is constant
// through the bends even during the orthographic camera move.
function trace(c, path, f, color, width, energy = 1) {
  let total = 0
  const lengths = path.slice(1).map(([x, y], i) => {
    const l = Math.hypot(path[i][0] - x, path[i][1] - y)
    total += l
    return l
  })
  let offset = clamp(f) * total
  c.save()
  c.strokeStyle = color
  c.lineWidth = width
  c.globalAlpha *= 0.48 * energy
  line(c, path)
  c.globalAlpha = Math.min(1, c.globalAlpha * 2.08)
  c.setLineDash([total * 0.24, total])
  c.lineDashOffset = total * 0.24 - offset
  c.lineWidth = width * 1.6
  line(c, path)
  for (let i = 0; i < lengths.length; i++) {
    if (offset <= lengths[i] && lengths[i]) {
      const x = path[i][0] + (offset / lengths[i]) * (path[i + 1][0] - path[i][0])
      const y = path[i][1] + (offset / lengths[i]) * (path[i + 1][1] - path[i][1])
      c.shadowColor = color
      c.shadowBlur = 9
      dot(c, x, y, width * 1.75, color)
      dot(c, x, y, width * 0.91, 'white')
      break
    }
    offset -= lengths[i]
  }
  c.restore()
}
const rainbow = [blue, violet, cyan]
function padPath(c, x, y, w, h, angle, r, amount, color) {
  c.save()
  c.translate(x, y)
  c.rotate(angle)
  c.beginPath()
  c.roundRect(-w / 2, -h / 2, w, h, r)
  c.strokeStyle = color
  c.setLineDash([2 * (w + h) * amount, 2 * (w + h)])
  c.stroke()
  c.restore()
}
export function signals(element) {
  const front = element.querySelector('#signals'),
    back = element.querySelector('#backplane')
  const c = front.getContext('2d'),
    bg = back.getContext('2d')
  const hint = document.querySelector('#signal-info')

  let current,
    request,
    visible = true,
    last = 0
  const update = () => {
    if (!request && visible && !reduced.matches) request = requestAnimationFrame(loop)
  }
  new IntersectionObserver(([entry]) => {
    visible = entry.isIntersecting
    if (visible) update()
  }).observe(element)
  function loop(ms) {
    request = 0
    if (ms - last > 40 && current) paint(ms)
    update()
  }
  function resize(w, h) {
    const ratio = Math.min(2, window.devicePixelRatio || 1)
    for (const canvas of [front, back]) {
      canvas.width = w * ratio
      canvas.height = h * ratio
      const g = canvas.getContext('2d')
      g.setTransform(ratio, 0, 0, ratio, 0, 0)
      g.lineJoin = 'round'
      g.lineCap = 'round'
    }
    current = null
  }

  function paint(now) {
    last = now
    const { pose, states, selected, focus, hold, tap, start } = current
    const { w, h, t, size: s, cx, cy, compact, wire, draft } = pose
    const time = reduced.matches ? 1 : now / 1000
    const phase = reduced.matches ? 0.57 : (time * 0.58) % 1
    const font = Math.min(20, Math.max(compact ? 10 : 12, s * 0.235))
    const pt = (k, z, dx = 0, dy = 0) => project(pose, k.side, k.x + dx, k.y + dy, z)
    const cap = (k) => {
      const state = states[k.i]
      return pt(k, state.z + 0.515, state.dx, state.dy)
    }
    c.clearRect(0, 0, w, h)
    bg.clearRect(0, 0, w, h)
    c.font = '550 ' + font + 'px "JetBrains Mono Variable",monospace'
    c.textAlign = 'center'
    c.textBaseline = 'middle'
    const home = 1 - ease(0.04, 0.44, t) + ease(3.66, 4, t)
    if (home > 0.01) {
      // Long tracks fan out from behind the hardware.
      bg.save()
      bg.globalAlpha = home * 0.5
      for (const side of [-1, 1]) {
        const direction = t < 2 ? side : -side
        const end = project(pose, side, side * 0.4, 0, 0.12)
        for (let i = 0; i < 5; i++) {
          const x = end[0] + s * (0.55 + 0.21 * i) * side
          const y = end[1] + s * direction * (2.06 + 0.175 * i)
          const path = [
            end,
            [x - side * s * 0.54, end[1]],
            [x, end[1] + direction * s * 0.54],
            [x, y - direction * s * 0.42],
            [x + side * 0.42 * s, y],
            [x + side * (1 + (i % 3) * 0.51) * s, y],
          ]
          trace(bg, path, (time * 0.21 + i * 0.23) % 1, rainbow[i % 3], 0.95, 0.49)
          dot(bg, ...path.at(-1), 2.6, '#9891d4')
        }
      }
      bg.restore()
    }
    const selectedKey = keys[focus]
    const mounted = t < 0.26 || t > 3.74
    const info = mounted && t < 0.26 && !compact && focus === 39 && tap === 'SPACE' && hold === 'Lower'
    if (info) {
      const [x, y] = cap(keys[39])
      const ly = Math.min(h - font * 1.8, y + 1.79 * s)
      const lx = x - s * 1.72
      const path = [
        [x, y + 0.5 * s],
        [x, ly - s * 0.41],
        [x - 0.41 * s, ly],
        [lx, ly],
      ]
      c.save()
      c.globalAlpha = home
      trace(c, path, phase, lime, 1.35)
      dot(c, ...path[0], 3.2, lime)
      c.restore()
      hint.style.display = 'block'
      hint.style.left = lx + 'px'
      hint.style.top = ly + 'px'
      hint.style.opacity = home
      hint.textContent = 'Hold for Lower'
    } else hint.style.display = 'none'
    const cutaway = ease(0.31, 0.9, t) - ease(1.09, 1.52, t)
    if (cutaway > 0.005) {
      c.save()
      c.globalAlpha = cutaway
      // Thin construction lines show which stem belongs to which cap.
      for (const k of keys) {
        if (!k.thumb && k.row !== 2) continue
        const part = states[k.i]
        const path = [
          pt(k, pose.pcb),
          pt(k, part.switchZ + 0.34, part.dx * 0.48, part.dy * 0.48),
          pt(k, part.z, part.dx, part.dy),
        ]
        if (k.i === selected) {
          path.reverse()
          trace(c, path, start == null ? phase : clamp((now - start) / 650), lime, 2)
          for (const p of path) dot(c, ...p, 3.8, lime)
        } else {
          c.setLineDash([2, 4])
          c.strokeStyle = '#c9d8fa52'
          c.lineWidth = 1
          line(c, path)
          c.setLineDash([])
        }
      }
      if (!compact && t > 0.73 && t < 1.15) {
        c.globalAlpha = ease(0.73, 0.97, t) - ease(1.02, 1.15, t)
        const k = keys[23],
          v = states[k.i]
        const labels = [
          ['Keycap', cap(k)],
          ['Switch', pt(k, v.switchZ + 0.32, v.dx * 0.48, v.dy * 0.48)],
          ['PCB', pt(k, pose.pcb)],
          ['Case', pt(k, pose.caseZ + 0.2)],
        ]
        for (let i = 0; i < labels.length; i++) {
          const [name, [x, y]] = labels[i]
          const tx = w - font * 1.25
          const ty = y + (i - 1.6) * s * 0.91
          const anchor = x + (0.4 + (i > 1 ? 0.21 : 0)) * s
          c.fillStyle = '#ded9ff'
          c.font = '500 ' + font + 'px "JetBrains Mono Variable",monospace'
          c.textAlign = 'right'
          c.fillText(name, tx, ty)
          c.strokeStyle = '#c4b8ff95'
          c.lineWidth = 1
          const ax = tx - c.measureText(name).width - font * 0.48
          line(c, [
            [anchor, y],
            [anchor + 0.16 * s, y],
            [ax - 0.24 * s, ty],
            [ax, ty],
          ])
          dot(c, anchor, y, 2.4, '#dcd3ff')
        }
      }
      c.restore()
    }
    if (wire > 0.005 || draft > 0.005) {
      c.save()
      const assembling = t > 3
      const progress = assembling ? ease(3.07, 3.44, t) : ease(2.07, 2.88, t)
      const all = clamp(wire + draft * (1 - ease(2.91, 2.98, t)))
      for (const k of keys) {
        const color = k.i === focus ? lime : rainbow[k.row % 3]
        const path = route(k).map(([x, y]) => project(pose, k.side, x, y, pose.pcb))
        const [x, y] = path[0]
        const delay = (5 - k.c) * 0.074 + k.row * 0.032
        const reveal = ease(delay, delay + 0.47, progress)
        const active = k.i === focus
        c.globalAlpha = all * (active ? 1 : 0.61) * clamp(!assembling ? 1 - reveal : reveal)
        if (c.globalAlpha > 0.005) {
          const f = active ? phase : (time * 0.38 + k.i * 0.211) % 1
          if (t > 2.16 && !assembling) path.reverse()
          trace(c, path, f, color, active ? 2.36 : Math.max(0.7, s * 0.018))
          c.beginPath()
          c.arc(x, y, s * 0.132, 0, Math.PI * 2)
          c.lineWidth = 1.6
          c.strokeStyle = color
          c.stroke()
          if (active) {
            c.beginPath()
            c.arc(x, y, s * (0.16 + 0.31 * phase), 0, Math.PI * 2)
            c.strokeStyle = lime
            c.stroke()
            dot(c, x, y, s * 0.08, lime)
          }
        }
        const dash = assembling ? 1 - reveal : reveal
        if (dash > 0) {
          c.globalAlpha = draft * (1 - ease(0.75, 1, states[k.i].opacity))
          c.lineWidth = 1.8
          padPath(c, x, y, s * 0.925, s * (k.h - 0.075), -k.angle - pose[k.side].a, s * 0.14, dash, color)
        }
      }
      if (wire > 0.001) {
        // Route the controller output to a live, human-readable binding.
        const k = selectedKey
        const y = Math.min(h - font * 1.8, cy + s * 3.59)
        const pin = project(pose, k.side, -k.side * 3.06, 0.29, pose.pcb)
        const path = [pin, [cx + k.side * s * 0.32, pin[1]], [cx, pin[1] + s * 0.32], [cx, y - font * 1.08]]
        c.globalAlpha = wire * (1 - ease(2.15, 2.43, t))
        trace(c, path, phase, lime, 1.75)
        const desc = 'SW' + String(k.i + 1).padStart(2, '0') + '  →  ' + tap + (hold ? ' / ' + hold : '')
        const wide = c.measureText(desc).width + font * 2.2
        c.beginPath()
        c.roundRect(cx - wide / 2, y - font, wide, 2 * font, 4)
        c.fillStyle = '#17222a'
        c.fill()
        c.strokeStyle = '#799d79'
        c.lineWidth = 1
        c.stroke()
        c.fillStyle = lime
        c.fillText(desc, cx, y)
      }
      c.restore()
    }
    if (draft > 0.01)
      link(
        c,
        pose,
        trace,
        phase,
        selectedKey,
        pt(selectedKey, pose.pcb),
        tap,
        hold,
        current.layer,
        states[focus].down,
      )
    // A real key event launches one expanding ring around the corresponding position.
    if (start != null && !reduced.matches) {
      const f = clamp((now - start) / 780)
      const k = keys[selected],
        state = states[selected]
      const pos = pose.burst > 0.6 ? pt(k, pose.pcb) : cap(k)
      c.save()
      c.strokeStyle = lime
      c.globalAlpha = (1 - f) * 0.94
      c.lineWidth = 1.8
      c.beginPath()
      c.arc(...pos, (0.41 + f * 0.76) * s, 0, 2 * Math.PI)
      c.stroke()
      c.restore()
      if (f >= 1) current.start = null
    }
  }
  return {
    resize,
    draw(frame) {
      current = frame
      paint(performance.now())
      update()
    },
  }
}
