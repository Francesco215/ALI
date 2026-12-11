import { keys, clamp, mix, ease } from './layout.js'
import { camera, lift, project } from './motion.js'
import { signals } from './signals.js'

export const reduced = matchMedia('(prefers-reduced-motion: reduce)')
const small = matchMedia('(max-aspect-ratio:1/1),(max-width:820px)')
const now = () => performance.now()

export function mountBoard(element, controller) {
  const canvas = element.querySelector('#model')
  const wiring = signals(element)
  const studio = element.closest('.studio')
  const editor = studio.querySelector('.editor')
  const story = studio.querySelector('.story')
  const buttons = keys.map((k) => {
    const button = document.createElement('button')
    button.className = 'key'
    button.dataset.key = k.i
    button.style.setProperty('--delay', Math.abs((k.i % 12) - 5.5) * 37 + 'ms')
    button.tabIndex = k.i === 39 ? 0 : -1
    element.append(button)
    controller.bind(button, k.i)
    return button
  })
  let w,
    h,
    renderer,
    request,
    start,
    pressAt,
    visible = true
  let px = 0,
    py = 0,
    tx = 0,
    ty = 0
  let travel = 0,
    target = 0,
    hover = -1,
    flashAt,
    flashEnd,
    swapAt,
    previous,
    painted
  const states = keys.map(() => ({ depth: 0, down: false }))
  const invalidate = () => {
    if (!request && visible) request = requestAnimationFrame(frame)
  }
  function resize() {
    w = element.clientWidth
    h = element.clientHeight
    if (!w || !h) return
    wiring.resize(w, h)
    renderer?.resize(w, h)
    invalidate()
  }
  new ResizeObserver(resize).observe(element)
  new IntersectionObserver(([entry]) => {
    visible = entry.isIntersecting
    if (visible) invalidate()
  }).observe(element)
  function frame(time) {
    request = 0
    if (!w || !h) return
    const dt = clamp(time - (previous || time - 17), 1, 100)
    previous = time
    const damp = (a, b, speed) =>
      Math.abs(a - b) < 0.001 || reduced.matches ? b : mix(a, b, 1 - Math.exp(-dt / speed))
    travel = damp(travel, target, 64)
    px = damp(px, tx, 99)
    py = damp(py, ty, 99)
    let moving = travel !== target || px !== tx || py !== ty
    const intro = reduced.matches || !start || travel > 0 ? 1 : clamp((time - start) / 1180)
    const swap = swapAt !== undefined ? (time - swapAt) / 870 : 2
    const pulse = flashAt !== undefined ? (time - flashAt) / 2150 : 2
    const v = controller.getView()
    element.classList.toggle('lower', v.layer === 'Lower')
    const focus = v.held >= 0 || states[v.selected].down ? v.selected : hover >= 0 ? hover : v.selected
    const t = reduced.matches || !renderer ? Math.round(travel) : travel
    const pose = camera(
      t,
      w,
      h,
      small.matches,
      renderer ? px : 0,
      renderer ? py : 0,
      renderer ? intro : 1,
      reduced.matches ? 2 : pulse,
    )
    pose.success = pulse >= 0.8 && flashAt !== undefined
    if (pose.compact)
      element.style.setProperty('--cut', 15 * (1 - ease(1, 1.56, t) + ease(3.44, 4, t)) + '%')
    element.style.top = pose.compact ? 31 * (1 - ease(0.1, 0.94, t) + ease(2.04, 2.85, t)) + '%' : ''
    const size = pose.size
    element.classList.toggle('poster', !renderer && t !== 3)
    if (!renderer) element.dataset.pose = t
    const copy = 1 - ease(0.08, 0.35, t) + ease(2.42, 2.78, t) - ease(3.07, 3.21, t) + ease(3.81, 3.97, t)
    studio.classList.toggle('burst', copy < 0.8)
    story.style.opacity = copy
    story.inert = copy < 0.25
    element.style.setProperty('--board-width', size * 17.54 + 'px')
    element.style.setProperty('--cx', pose.cx + 'px')
    element.style.setProperty('--cy', pose.cy + 'px')
    element.style.setProperty('--camera', pose.model)
    studio.style.setProperty('--editor', pose.editor)
    editor.inert = pose.editor < 0.65
    for (const k of keys) {
      const b = buttons[k.i],
        state = states[k.i]
      const delay = (pose[k.side].x + k.x + 8.5) * 0.034
      const phase = reduced.matches ? 2 : swap - delay
      const flip = phase > 0 && phase < 0.38 ? Math.sin((Math.PI * phase) / 0.38) : 0
      const wave = reduced.matches ? 0 : Math.max(0, 1 - Math.abs(pulse * 1.65 - 0.68 - delay) * 6)
      const current = phase < 0.19 ? painted[k.i] : v.labels[k.i]
      const active = v.selected === k.i || v.held === k.i
      const over = hover === k.i
      const goal = state.down ? 1 : over ? -0.28 : 0
      state.depth = damp(state.depth, goal, 38)
      if (state.depth !== goal) moving = true
      state.label = current
      state.active = active
      state.over = over
      state.wave = Math.max(wave, flip)
      lift(pose, k, state, flip)
      const d = (5 - k.c) * 0.074 + k.row * 0.032
      state.opacity =
        ease(d + 0.21, d + 0.47, ease(2.07, 2.88, t)) - ease(d + 0.08, d + 0.4, ease(3.07, 3.44, t))
      const [x, y] =
        pose.burst > 0.54
          ? project(pose, k.side, k.x, k.y, pose.pcb)
          : project(pose, k.side, k.x + state.dx, k.y + state.dy, state.z + 0.515)
      const bw = size * 0.925,
        bh = size * (k.h - 0.075) * Math.cos(pose.tilt)
      if (b.textContent !== current) b.textContent = current
      const label =
        (t > 0.5 && t < 2.5 ? 'Trace ' : 'Edit ') +
        current +
        (v.holds[k.i] ? ' · hold for ' + v.holds[k.i] : '') +
        ' · position ' +
        (k.i + 1)
      if (b.ariaLabel !== label) b.ariaLabel = label
      b.classList.toggle('shift-hold', v.holds[k.i] === 'Shift')
      b.classList.toggle('selected', active)
      b.classList.toggle('pressed', state.down)
      b.classList.toggle('wave', state.wave > 0.38)
      b.style.setProperty('--flat', clamp(state.opacity))
      b.style.width = bw + 'px'
      b.style.height = bh + 'px'
      b.style.fontSize =
        size *
          (current.length > 6 ? 0.145 : current.length > 3 ? 0.223 : current.length === 1 ? 0.342 : 0.29) +
        'px'
      b.style.transform =
        'translate3d(' +
        (x - bw * 0.5) +
        'px,' +
        (y - bh * 0.5 - pose.draft * flip * size * 0.14) +
        'px,0) rotate(' +
        -(pose[k.side].a + k.angle + (pose.burst > 0.54 ? 0 : state.rz)) +
        'rad)'
    }
    const animate = moving || (!reduced.matches && (intro < 1 || swap < 1 || pulse < 1))
    if (pose.model > 0 && renderer) {
      renderer.draw(pose, states, animate)
      element.classList.add('ready')
    }
    wiring.draw({
      pose,
      states,
      selected: v.selected,
      focus,
      layer: v.layer,
      hold: v.holds[focus],
      tap: v.labels[focus],
      start: pressAt,
    })
    if (animate) invalidate()
  }

  element.addEventListener('pointermove', (ev) => {
    if (ev.pointerType !== 'mouse' || reduced.matches || !renderer || (travel > 0.1 && travel < 3.96))
      return
    const rect = element.getBoundingClientRect()
    tx = (2 * (ev.clientX - rect.x)) / w - 1
    ty = (2 * (ev.clientY - rect.y)) / h - 1
    invalidate()
  })
  element.addEventListener('pointerleave', () => {
    tx = ty = 0
    hover = -1
    invalidate()
  })
  function fallback() {
    renderer = null
    element.classList.remove('ready')
    canvas.hidden = true
    invalidate()
  }
  async function load() {
    try {
      const gl = canvas.getContext('webgl2', { alpha: true, antialias: false })
      if (!gl) return fallback()
      const [mod] = await Promise.all([
        import('./render.js'),
        document.fonts.load('720 18px "JetBrains Mono Variable"'),
      ])
      renderer = mod.createRenderer(canvas, gl)
      canvas.addEventListener('webglcontextlost', fallback)
      resize()
      start = now()
    } catch (e) {
      console.warn('Using the lightweight keymap view.', e)
      fallback()
    }
  }
  load()
  return {
    travel(value) {
      if (target !== value) {
        target = value
        invalidate()
      }
    },
    refresh: invalidate,
    hover(i) {
      hover = i
      invalidate()
    },
    press(i, on) {
      states[i].down = on
      if (on) pressAt = now()
      invalidate()
    },
    swap(old) {
      painted = old
      swapAt = now()
      invalidate()
    },
    flash() {
      flashAt = now()
      clearTimeout(flashEnd)
      flashEnd = setTimeout(() => {
        flashAt = undefined
        invalidate()
      }, 5300)
      invalidate()
    },
    focus(i) {
      buttons.forEach((b, j) => (b.tabIndex = i === j ? 0 : -1))
      buttons[i].focus({ preventScroll: true })
    },
  }
}
