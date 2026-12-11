import boards from './catalog.json'
const samples = ['Corne', 'Lily58', 'Sofle', 'Glove80']
const sorted = [...boards].sort(
  (a, b) =>
    ((samples.indexOf(a.name) + 5) % 5) - ((samples.indexOf(b.name) + 5) % 5) ||
    a.name.localeCompare(b.name),
)
function diagram(board) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg')
  svg.setAttribute('aria-hidden', 'true')
  const bounds = [Infinity, Infinity, -Infinity, -Infinity]
  for (const { x, y, w = 1, h = 1, r = 0, rx = 0, ry = 0 } of board.keys) {
    const rect = document.createElementNS(svg.namespaceURI, 'rect')
    for (const [name, value] of Object.entries({
      x: x + 0.065,
      y: y + 0.065,
      width: w - 0.13,
      height: h - 0.13,
      rx: 0.12,
      transform: 'rotate(' + r + ' ' + rx + ' ' + ry + ')',
    }))
      rect.setAttribute(name, value)
    svg.append(rect)
    const a = (r * Math.PI) / 180
    for (const u of [x - rx, x + w - rx])
      for (const v of [y - ry, y + h - ry]) {
        const px = rx + u * Math.cos(a) - v * Math.sin(a),
          py = ry + v * Math.cos(a) + u * Math.sin(a)
        bounds[0] = Math.min(bounds[0], px)
        bounds[1] = Math.min(bounds[1], py)
        bounds[2] = Math.max(bounds[2], px)
        bounds[3] = Math.max(bounds[3], py)
      }
  }
  const [x, y, right, bottom] = bounds
  svg.setAttribute('viewBox', [x, y, right - x, bottom - y].join(' '))
  return svg
}
export function library(h, open, repo) {
  const input = h('input', '', 'board-search')
  input.type = 'search'
  input.placeholder = 'Board or key count…'
  input.ariaLabel = 'Search built-in layouts'
  const grid = h('div', '', 'board-grid')
  const results = h('div', '', 'board-summary')
  results.setAttribute('aria-live', 'polite')
  const cards = sorted.map((board) => {
    const card = h('figure', '')
    const caption = h('figcaption', board.name)
    caption.append(h('small', board.keys.length + ' keys'))
    card.append(diagram(board), caption)
    grid.append(card)
    return { card, terms: (board.name + ' ' + board.id + ' ' + board.keys.length).toLowerCase() }
  })
  input.oninput = () => {
    const query = input.value.toLowerCase().trim()
    let count = 0
    for (const { card, terms } of cards) {
      card.hidden = !terms.includes(query)
      if (!card.hidden) count++
    }
    grid.scrollTop = 0
    results.textContent = count
      ? count + ' of ' + cards.length + ' · Default layouts'
      : 'No match. You can also use your own info.json.'
  }
  input.oninput()
  const guide = h('a', 'Custom layouts and QMK ↗', 'guide')
  guide.href = repo + '/blob/HEAD/SPEC.md#which-layout-a-keyboard-is-drawn-with'
  guide.target = '_blank'
  guide.rel = 'noopener'
  open('Built-in layouts', input, results, grid, guide)
}
