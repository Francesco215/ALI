// Measure both ends in the loaded typeface so the initials land on the live title.
export async function boot(reduced) {
  const screen = document.querySelector('#boot')
  const title = document.querySelector('#full-name')
  const target = document.querySelector('#initials')
  const command = screen.querySelector('.command span')
  const controller = new AbortController()
  function end() {
    controller.abort()
    clearTimeout(failsafe)
    document.documentElement.classList.remove('intro-active')
    screen.remove()
    document.body.classList.remove('starting')
    target.style.visibility = ''
  }
  const failsafe = setTimeout(end, 6000)
  if (reduced || window.scrollY || location.hash) return end()
  document.documentElement.classList.add('intro-active')
  window.addEventListener('keydown', (event) => {
    if (event.key === 'Escape' || event.key === 'Tab') return end()
    if ([' ', 'PageUp', 'PageDown', 'Home', 'End', 'ArrowUp', 'ArrowDown'].includes(event.key)) {
      event.preventDefault()
      event.stopImmediatePropagation()
    }
  }, { capture: true, signal: controller.signal })
  const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
  const letters = Array.from(title.textContent, (ch) => {
    const node = document.createElement('span')
    node.textContent = ch
    return node
  })
  title.replaceChildren(...letters)
  await Promise.race([document.fonts.ready, wait(450)])
  if (!screen.isConnected) return
  const keep = letters.filter((node) => /[A-Z]/.test(node.textContent))
  const drop = letters.filter((node) => !keep.includes(node)).reverse()
  const cmd = "sed 's/[a-z ]//g'"
  await wait(245)
  for (const ch of cmd) {
    if (!screen.isConnected) return
    command.textContent += ch
    await wait(34)
  }
  await wait(120)
  for (const node of drop) {
    if (!screen.isConnected) return
    node.style.color = '#7aa2f7'
    node.textContent = '░'
    node.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 92, fill: 'forwards' })
    await wait(19)
  }
  if (!screen.isConnected) return
  const rect = title.getBoundingClientRect()
  const dst = target.getBoundingClientRect()
  const pitch = keep[0].getBoundingClientRect().width
  const scale = dst.height / keep[0].getBoundingClientRect().height
  const motion = { duration: 1130, fill: 'forwards' }
  const easing = 'cubic-bezier(.68,0,.24,1)'
  target.style.visibility = 'hidden'
  keep.forEach((node, i) => {
    const r = node.getBoundingClientRect()
    const mid = rect.left + rect.width / 2 + (i - 1) * pitch - r.left - pitch / 2
    const dx = dst.left + (dst.width * (i + 0.5)) / 3 - r.left - pitch / 2
    const dy = dst.top + dst.height / 2 - r.top - r.height / 2
    node.animate(
      [
        { transform: 'none', easing },
        { transform: 'translateX(' + mid + 'px)', offset: 0.37 },
        { transform: 'translateX(' + mid + 'px)', offset: 0.51, easing },
        { transform: 'translate(' + dx + 'px,' + dy + 'px) scale(' + scale + ')' },
      ],
      motion,
    )
  })
  for (const el of screen.querySelectorAll('img,.command'))
    el.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 400, fill: 'forwards' })
  screen.animate([{ backgroundColor: '#0d1118', offset: 0.46 }, { backgroundColor: 'transparent' }], motion)
  await wait(1130)
  end()
}
