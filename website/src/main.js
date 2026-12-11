import '@fontsource-variable/jetbrains-mono/index.css'
import { closing } from './closing'
import { demo } from './demo'
import { reduced } from './board'
import { clamp, ease } from './layout'

const app = demo(() => go(3))
const tour = document.querySelector('#tour')
const stage = document.querySelector('#stage')
const chapters = [...document.querySelectorAll('.chapter')]
const steps = [...document.querySelectorAll('[data-step]')]
const next = document.querySelector('#next')
const play = document.querySelector('#play')
const resume = document.querySelector('#resume')
let step = -1,
  span,
  top,
  value = 0,
  playing = false,
  task = 0,
  seek = 0,
  pausedAt
const titles = ['Scroll to explore', 'Trace the signal', 'Open the keymap', 'Reassemble', 'Explore MCP']
function onScroll() {
  value = clamp((scrollY - top) / span, 0, 4)
  const index = Math.round(value)
  stage.style.setProperty('--progress', ((value + 0.5) / 4.5) * 100 + '%')
  if (step !== index) {
    step = index
    stage.dataset.scene = index
    chapters.forEach((c, i) => {
      c.inert = step !== i
      c.classList.toggle('active', i === step)
      c.classList.toggle('before', i < step)
      if (i === step) steps[i].setAttribute('aria-current', 'step')
      else steps[i].removeAttribute('aria-current')
    })
    document.querySelector('.counter b').textContent = '0' + (index + 1)
    document.querySelector('#next-text').textContent = playing ? 'Pause story' : titles[step]
  }
  app.scroll(value, step)
}
function measure() {
  top = Math.max(0, stage.offsetHeight - innerHeight)
  stage.style.top = -top + 'px'
  span = Math.max(1, (tour.offsetHeight - stage.offsetHeight) / 4.24)
  onScroll()
}
new ResizeObserver(measure).observe(stage)
addEventListener('resize', measure)
addEventListener('scroll', onScroll, { passive: true })
measure()
function stop() {
  cancelAnimationFrame(task)
  if (!playing) return
  playing = false
  pausedAt = value
  stage.classList.remove('playing')
  play.lastChild.textContent = 'Play story'
  document.querySelector('#next-text').textContent = titles[step]
  resume.textContent = '▶'
  resume.setAttribute('aria-label', 'Play story')
  app.release()
}
function go(n) {
  stop()
  pausedAt = undefined
  const y = n === 5 ? tour.offsetHeight : n === 0 ? 0 : top + n * span
  scrollTo({ top: y, behavior: reduced.matches ? 'instant' : 'smooth' })
}
next.onclick = () => (playing ? stop() : go(step + 1))
steps.forEach((b, i) => (b.onclick = () => go(i)))

// The play button animates the very same scroll positions as manual scrubbing.
// Each scene holds at its camera mark long enough to see the response.
const times = [0, 4050, 9980, 15750, 22750]
const dwell = [700, 1920, 1820, 3440]
function position(ms) {
  let pos = 0
  for (let i = 0; i < 4; i++) {
    const f = ease(times[i] + dwell[i], times[i + 1], ms)
    // Slow the outward burst around its widest point so the viewer
    // sees individual rotating caps before they leave the frame.
    if (i === 1 || i === 3) {
      const midpoint = i === 1 ? 0.434 : 0.342
      const u = f - 0.5
      const side = u < 0 ? midpoint : 1 - midpoint
      const drift = 0.32 * u
      pos += midpoint + drift + Math.sign(u) * Math.pow(2 * Math.abs(u), 2.6) * (side - 0.16)
    } else pos += f
  }
  return pos
}
function timeFor(pos) {
  if (Math.abs(pos - Math.round(pos)) < 0.015) return times[Math.round(pos)]
  let lo = 0,
    hi = times[4]
  for (let i = 0; i < 18; i++) {
    const mid = (lo + hi) / 2
    if (position(mid) < pos) lo = mid
    else hi = mid
  }
  return lo
}
function start() {
  if (playing) return stop()
  playing = true
  stage.classList.add('playing')
  play.lastChild.textContent = 'Pause'
  resume.textContent = 'Ⅱ'
  resume.setAttribute('aria-label', 'Pause story')
  document.querySelector('#next-text').textContent = 'Pause story'
  const resuming = Math.abs(value - pausedAt) < 0.004 && seek < 26500
  if (!resuming) {
    seek = timeFor(value > 3.74 ? 0 : value)
    if (seek < times[3]) app.cue()
  }
  const begin = performance.now() - seek
  let pinged = seek > 5700,
    held = false,
    fired = seek > 23100
  function playFrame(ms) {
    const t = (seek = ms - begin)
    const pos = position(t)
    if (t > 4510 && t < 5870 && !pinged) {
      app.tapSwitch()
      pinged = true
    }
    if (t > 16450 && t < 18650 && !held) {
      held = true
      app.sample()
    }
    if (t >= 18650 && held) {
      held = false
      app.release()
    }
    if (t > 23000 && !fired) {
      app.update()
      fired = true
    }
    window.scrollTo({ top: top + span * (reduced.matches ? Math.round(pos) : pos), behavior: 'instant' })
    if (t > 26500) {
      stop()
      pausedAt = undefined
      return
    }
    task = requestAnimationFrame(playFrame)
  }
  task = requestAnimationFrame(playFrame)
}
play.onclick = resume.onclick = start
for (const type of ['wheel', 'touchstart', 'keydown', 'pointerdown']) {
  window.addEventListener(
    type,
    (e) => {
      if (
        !playing ||
        ((type === 'pointerdown' ||
          type === 'touchstart' ||
          (type === 'keydown' && (e.key === ' ' || e.key === 'Enter'))) &&
          e.target.closest?.('#play,#resume,#next'))
      )
        return
      stop()
    },
    { passive: true, capture: true },
  )
}
// A pointer click on a transport control should leave Space free for the demo.
stage.addEventListener('click', (e) => {
  const button = e.target.closest('button')
  if (e.detail && button === document.activeElement && !button?.matches('.key')) button.blur()
})
document.addEventListener('visibilitychange', () => {
  if (document.hidden) stop()
})
closing(reduced)
