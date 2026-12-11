import { wings, wingAngle, paintKey } from './wings'
import { base, ease } from './layout'

// On entry the same 42 keys lose their legends and turn into the brand mark.
export function closing(reduced) {
  const canvas = document.querySelector('#wings')
  const ctx = canvas.getContext('2d')
  canvas.width = 1440
  canvas.height = 800
  const dust = Array.from({ length: 209 }, () => ({
    x: Math.random() * 1440,
    y: Math.random() * 800,
    seed: Math.random() * 8,
  }))
  let start = performance.now(),
    frame,
    last = 0,
    active = false
  function paint(ms) {
    const t = reduced.matches ? 0 : (ms - start) / 1000
    const reveal = reduced.matches ? 1 : ease(0.35, 2.1, t)
    ctx.clearRect(0, 0, 1440, 800)
    ctx.textAlign = 'center'
    ctx.textBaseline = 'middle'
    ctx.font = '23px "JetBrains Mono Variable",monospace'
    ctx.fillStyle = '#7aa2f7'
    for (const p of dust) {
      ctx.globalAlpha = 0.22 + 0.13 * Math.cos(t * 2 + p.seed)
      ctx.fillText('·:∙+.･:·'[Math.floor(t + p.seed) % 8], p.x, p.y + Math.sin(t + p.seed) * 5)
    }
    ctx.save()
    ctx.translate(720, 400)
    ctx.scale(87, 87)
    for (const key of wings(wingAngle * reveal)) {
      ctx.save()
      const d = Math.abs(key.x)
      const wave = Math.pow((1 + Math.cos(d * 0.87 - 2.2 * t)) / 2, 5)
      const fade = reduced.matches ? 1 : ease(0.42, 1.44, t - d * 0.08)
      ctx.translate(
        Math.sign(key.x) * (1 - reveal) * 0.65,
        reduced.matches ? 0 : d * 0.016 * Math.sin(2 * t),
      )
      ctx.globalAlpha = 1
      ctx.fillStyle = '#202c40'
      paintKey(ctx, key)
      ctx.lineWidth = 0.024
      ctx.strokeStyle = '#525978'
      ctx.stroke()
      ctx.fillStyle = '#7aa2f7'
      ctx.globalAlpha = fade
      ctx.fill()
      ctx.globalAlpha = wave * 0.45 * fade
      ctx.fillStyle = '#e1edff'
      ctx.fill()
      if (fade < 1) {
        ctx.globalAlpha = 1 - fade
        const name = base[key.i]
        ctx.font = 'bold ' + Math.min(0.33, 1.08 / name.length) + 'px "JetBrains Mono Variable",monospace'
        ctx.fillText(name, 0, 0)
      }
      ctx.restore()
    }
    ctx.restore()
  }
  function tick(ms) {
    if (ms - last > 32) {
      paint(ms)
      last = ms
    }
    frame = requestAnimationFrame(tick)
  }
  function show(visible) {
    active = visible
    cancelAnimationFrame(frame)
    if (!visible) return
    start = performance.now()
    paint(start)
    if (!reduced.matches) frame = requestAnimationFrame(tick)
  }
  new IntersectionObserver(([entry]) => show(entry.intersectionRatio >= 0.38), {
    threshold: [0, 0.38],
  }).observe(canvas)
  reduced.addEventListener('change', () => show(active))
  paint(performance.now())
}
