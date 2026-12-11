import { library } from './library'
import { mountBoard } from './board'
import { keys, base, lower, raise, dvorak, layers, factoryMap } from './layout'

const $ = (s) => document.querySelector(s)
const $$ = (s) => [...document.querySelectorAll(s)]
const repo = 'https://github.com/francesco215/ali'
const modal = $('dialog')
const content = $('#content')
const test = $('.readout')
const keyName = (v) => (v === '▽' ? 'Transparent' : v)
const h = (tag, value, cls) => {
  const el = document.createElement(tag)
  el.textContent = value
  if (cls) el.className = cls
  return el
}
const button = (name, action, cls) => {
  const b = h('button', name, cls)
  b.onclick = action
  return b
}
const description = (label, help) => {
  const block = h('span', label)
  block.append(h('small', help))
  return block
}

function open(title, ...nodes) {
  $('#dialog-title').textContent = title
  content.replaceChildren(...nodes)
  if (!modal.open) modal.showModal()
  ;(content.querySelector('input,select,button,a') || $('#close')).focus({ preventScroll: true })
}
const close = () => modal.close()
$('#close').onclick = close
modal.addEventListener('click', (e) => {
  if (e.target !== modal) return
  const r = modal.getBoundingClientRect()
  if (e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom) close()
})
function download() {
  const links = [
    ['macOS preview', 'Apple Silicon · macOS 15+ · .zip', 'mac-test-v0.1.0/ALI-macos-arm64.zip'],
    ['Ubuntu / Debian', 'x86-64 · .deb', 'ALI-amd64.deb'],
    ['Linux AppImage', 'x86-64 · portable', 'ALI-x86_64.AppImage'],
  ].map(([label, notes, file]) => {
    const a = h('a', '', 'option')
    a.href = repo + '/releases/' + (file.includes('/') ? 'download/' : 'latest/download/') + file
    a.append(description(label, notes), h('span', '↓', 'blue'))
    return a
  })
  const info = h('a', 'Install guide & first launch ↗', 'guide')
  info.href = repo + '#install'
  info.target = '_blank'
  info.rel = 'noopener'
  open('Download ALI', ...links, info)
}

const bindings = [
  ['Common', ['SPACE', 'ENTER', 'BACKSPACE', 'TAB', 'ESC', 'DELETE', 'CAPS', 'MO 1', 'MO 2', '▽']],
  ['Letters', [...'ABCDEFGHIJKLMNOPQRSTUVWXYZ']],
  ['Numbers', [...'1234567890']],
  ['Navigation', ['←', '↓', '↑', '→', 'HOME', 'END', 'PGUP', 'PGDN']],
  ['Modifiers', ['LCTRL', 'LSHFT', 'LGUI', 'LALT', 'RCTRL', 'RSHFT', 'RGUI', 'RALT']],
  ['Function keys', Array.from({ length: 12 }, (_, i) => 'F' + (i + 1))],
  ['Other', [...new Set([...base, ...lower, ...raise])]],
]
const holdOptions = [['Hold', ['None', 'Lower', 'Raise', 'Shift', 'Ctrl', 'Alt', 'GUI']]]
function selectField(name, options, value) {
  const label = h('label', name, 'field')
  const select = h('select', '')
  const seen = new Set()
  for (const [title, values] of options) {
    const group = h('optgroup', '')
    group.label = title
    for (const key of values)
      if (!seen.has(key)) {
        seen.add(key)
        group.append(new Option(keyName(key), key))
      }
    select.append(group)
  }
  select.value = value
  label.append(select)
  return [label, select]
}
const storageKey = 'ali.website.history.v1'
function readLocal() {
  try {
    const data = JSON.parse(localStorage.getItem(storageKey))
    if (Array.isArray(data))
      return data
        .filter(
          (item) =>
            item &&
            typeof item.label === 'string' &&
            layers.every(
              (_, i) =>
                item.map?.keys?.[i]?.length === 42 &&
                item.map?.holds?.[i] &&
                item.map.keys[i].every((key) => typeof key === 'string'),
            ),
        )
        .slice(0, 12)
  } catch {
    /* Optional local storage may be blocked. */
  }
  return []
}

export function demo(showKeymap) {
  let map = factoryMap(),
    selected = 39,
    layer = 0,
    held = -1,
    hover = -1
  let testing = false,
    typed = '',
    chapter = 0,
    flash = false,
    flashTimer,
    noteTimer
  let pending = '',
    note = '',
    mode = 'NORMAL',
    holdTimer,
    activeKey,
    heldLayer
  const history = readLocal(),
    undoList = []
  const start = factoryMap()
  start.holds[0] = {}
  const examples = [
    { label: 'Space holds Lower', map: factoryMap() },
    { label: 'Corne base layout', map: start },
  ]
  const current = () => heldLayer ?? layer
  const labels = () => map.keys[current()]
  const board = mountBoard($('#board'), {
    getView: () => {
      // Keep the initiating binding on the depressed key as the other keys
      // resolve to their momentary layer.
      const display = [...labels()]
      const holds = { ...map.holds[current()] }
      if (held >= 0) {
        display[held] = map.keys[layer][held]
        holds[held] = map.holds[layer][held]
      }
      return { labels: display, selected, held, layer: layers[current()], holds }
    },
    bind(b, i) {
      let tapped = false
      b.onpointerenter = (e) => {
        if (e.pointerType === 'mouse' && !activeKey) preview(i)
      }
      b.onpointerleave = () => {
        if (hover === i) preview(-1)
      }
      b.oncontextmenu = (e) => e.preventDefault()
      b.onpointerdown = (e) => {
        tapped = false
        if (e.button !== 0 || activeKey || flash) return
        b.setPointerCapture(e.pointerId)
        begin(i, e.pointerId)
      }
      b.onpointercancel = (e) => finish(e.pointerId, false)
      b.onpointerup = (e) => {
        const box = b.getBoundingClientRect()
        const inside =
          e.clientX >= box.left && e.clientX <= box.right && e.clientY >= box.top && e.clientY <= box.bottom
        tapped = finish(e.pointerId, inside, true)
      }
      b.onclick = (e) => {
        // Wait for click so a synthetic touch click can't land on the newly
        // opened dialog. Keyboard activation has no corresponding pointerdown.
        if ((tapped || e.detail === 0) && !flash) choose(i)
        tapped = false
      }
      b.onfocus = () => {
        if (b.matches(':focus-visible')) preview(i)
      }
      b.onblur = () => {
        if (hover === i) preview(-1)
      }
    },
  })
  function preview(i) {
    hover = i
    board.hover(i)
    readout()
  }
  function message(text, duration = 2300) {
    clearTimeout(noteTimer)
    note = text
    readout()
    noteTimer = setTimeout(() => {
      note = ''
      readout()
    }, duration)
  }
  function readout() {
    const hint = (text, cls) => h('span', text, cls)
    if (flash) return
    if (note) {
      test.replaceChildren(hint(note, 'green'))
    } else if (testing) {
      test.replaceChildren(typed || 'Type here to test…', hint('▏', 'caret'))
      test.scrollLeft = test.scrollWidth
    } else if (heldLayer != null) {
      test.replaceChildren(hint('[Layer] ', 'amber'), layers[heldLayer], ' active')
    } else {
      const i = activeKey ? selected : hover >= 0 ? hover : selected
      const hold = map.holds[current()][i],
        tap = keyName(labels()[i])
      if (chapter === 1) {
        test.replaceChildren(
          hint('SW' + String(i + 1).padStart(2, '0') + '  ', 'amber'),
          hint(activeKey ? 'CLOSED' : 'OPEN'),
          activeKey ? '  →  key down' : '  ·  Press any letter',
        )
      } else if (chapter === 2) {
        test.replaceChildren(
          hint('SW' + String(i + 1).padStart(2, '0') + '  ', 'amber'),
          hint(tap),
          ' → ',
          hold ? 'tap / hold' : 'key press',
        )
      } else if (hold) {
        const isLayer = layers.includes(hold)
        test.replaceChildren(
          hint(isLayer ? '[Layer on hold]' : '[Mod on hold]', 'amber'),
          ' tap ',
          hint('[' + tap + ']'),
          ' hold ',
          hint('[' + hold + ']'),
        )
      } else if (tap.startsWith('MO ')) {
        test.replaceChildren(hint('[Momentary]', 'amber'), ' hold ', hint('[' + layers[+tap.at(-1)] + ']'))
      } else {
        test.replaceChildren(
          hint('[' + layers[current()] + ']', 'amber'),
          ' ',
          hint('[' + tap + ']'),
          ' · Select to edit',
        )
      }
    }
  }
  // The example operates on the current Base layout, including custom edits.
  const positions = [16, 19]
  const batch = $('#apply-batch')
  const diff = $('#diff')
  let lastPreview
  function updateBatch() {
    if (lastPreview === map) return
    lastPreview = map
    const changes = positions.filter((i) => map.holds[0][i] !== 'Shift')
    $('#first-tap').textContent = keyName(map.keys[0][positions[0]])
    $('#second-tap').textContent = keyName(map.keys[0][positions[1]])
    diff.replaceChildren(
      ...positions.map((i) => {
        const row = h('div', '')
        row.append(
          h('b', keyName(map.keys[0][i])),
          h('span', 'hold'),
          h('span', map.holds[0][i] || 'None'),
          h('span', '→'),
          h('strong', 'Shift'),
        )
        return row
      }),
    )
    batch.textContent = changes.length ? 'Apply in demo ↵' : 'View in keymap ↗'
  }
  batch.onclick = () => {
    if (activeKey) finish(activeKey.token, false)
    const changes = positions.filter((i) => map.holds[0][i] !== 'Shift')
    testing = false
    if (changes.length) {
      const next = structuredClone(map)
      for (const i of changes) next.holds[0][i] = 'Shift'
      replace(next, 'Hold for Shift on Base', false)
    }
    selected = positions[0]
    layer = 0
    preview(-1)
    sync()
    batch.blur()
    showKeymap()
    if (changes.length) message('✓ Shift holds applied · u to undo', 4400)
  }
  function assistant() {
    const guide = h('a', 'Assistant connection docs ↗', 'guide')
    guide.href = repo + '/blob/HEAD/SPEC.md#assistant-connections'
    guide.target = '_blank'
    guide.rel = 'noopener'
    const list = h('ol', '', 'setup')
    const first = h('li', 'Open your keymap in the ALI desktop app. Run ')
    first.append(h('code', ':assistant'), ' or choose Assistant setup from Help.')
    list.append(
      first,
      h('li', 'Copy the MCP command ALI generates for your computer and add it to your coding agent.'),
      h('li', 'Keep ALI open. Ask your agent to explain a binding or preview an edit.'),
    )
    open('Connect your coding agent', list, guide)
  }
  function sync() {
    updateBatch()
    $('.mode').textContent = testing
      ? 'TEST'
      : flash
        ? mode
        : ['NORMAL', 'SWITCH', 'MATRIX', 'NORMAL', 'USB'][chapter]
    $('#exit-test').hidden = !testing
    $('.test').classList.toggle('testing', testing)
    $('.filename').classList.toggle('dirty', !!pending)
    $$('[data-layer]').forEach((b) =>
      b.setAttribute('aria-pressed', String(+b.dataset.layer === current())),
    )
    $('[data-action="preset"]').textContent = 'Try ' + (map.preset === 'Dvorak' ? 'QWERTY' : 'Dvorak')
    $('.file').classList.toggle('dirty', !!pending)
    $('.file').title = pending ? 'Unsaved changes · Choose layout' : 'Choose layout'
    readout()
    board.refresh()
  }
  function replace(next, label, animate = true) {
    undoList.push({ map, pending, layer })
    if (undoList.length > 64) undoList.shift()
    if (animate) board.swap(labels())
    map = next
    pending = label
    sync()
  }
  function undo() {
    if (!undoList.length) return message('No edits to undo')
    const last = undoList.pop()
    board.swap(labels())
    map = last.map
    pending = last.pending
    layer = last.layer
    sync()
    message('Undone · ' + layers[layer])
  }
  function save() {
    history.unshift({ map, label: pending || 'Saved ' + map.preset + ' layout' })
    history.splice(12)
    let local = true
    try {
      localStorage.setItem(storageKey, JSON.stringify(history))
    } catch {
      local = false
    }
    pending = ''
    sync()
    message(local ? '✓ Saved locally · View History' : '✓ Saved for this session')
  }
  function showHistory() {
    const list = h('div', '', 'history')
    ;[...history, ...examples].forEach(({ label, map: snapshot }, i) => {
      const b = button(
        '',
        () => {
          close()
          replace(snapshot, 'Restored ' + label)
          layer = 0
          sync()
          message('✓ Restored ' + snapshot.preset)
        },
        'option',
      )
      b.append(
        description(label, i < history.length ? 'Local save' : 'Example'),
        h('span', 'Restore', 'green'),
      )
      list.append(b)
    })
    open(
      'History',
      h(
        'p',
        'Save keeps up to 12 layouts in this browser. Restore one to try it in the demo.',
        'help-text',
      ),
      list,
    )
  }
  function preset(name) {
    const next = structuredClone(map)
    next.keys[0] = [...(name === 'Dvorak' ? dvorak : base)]
    next.preset = name
    replace(next, name + ' on Base')
    layer = 0
    sync()
    message('✓ ' + name + ' applied to Base')
  }
  function setLayer(n) {
    if (layer !== n) board.swap(labels())
    layer = n
    sync()
    message('Layer ' + n + ' · ' + layers[n], 1000)
  }
  function layouts() {
    const rows = [h('h3', 'Base layout')]
    for (const name of ['QWERTY', 'Dvorak']) {
      const b = button(
        name,
        () => {
          close()
          preset(name)
        },
        'option',
      )
      if (name === map.preset) b.append(h('span', '✓', 'green'))
      rows.push(b)
    }
    rows.push(h('h3', 'Layers'))
    layers.forEach((name, i) => {
      const b = button(
        i + ' ' + name,
        () => {
          close()
          setLayer(i)
        },
        'option',
      )
      if (i === layer) b.append(h('span', 'Active', 'green'))
      rows.push(b)
    })
    rows.push(
      button(
        'Reset demo keymap',
        () => {
          close()
          replace(factoryMap(), 'Reset to Corne')
          layer = 0
          selected = 39
          sync()
        },
        'guide',
      ),
    )
    open('corne.keymap', ...rows)
  }
  function edit(i) {
    selected = i
    preview(-1)
    const l = layer
    const old = map.keys[l][i],
      hold = map.holds[l][i] || 'None'
    const [tapField, tap] = selectField('Tap', bindings, old)
    const [holdField, holdSelect] = selectField('Hold', holdOptions, hold)
    const form = h('form', '')
    const submit = h('button', 'Apply binding ↵', 'primary')
    form.append(tapField, holdField, submit)
    form.onsubmit = (e) => {
      e.preventDefault()
      close()
      if (tap.value === old && holdSelect.value === hold) return
      const next = structuredClone(map)
      next.keys[l][i] = tap.value
      if (holdSelect.value !== 'None') next.holds[l][i] = holdSelect.value
      else delete next.holds[l][i]
      replace(
        next,
        (tap.value === old ? old + ' hold → ' + holdSelect.value : old + ' → ' + tap.value) +
          ' on ' +
          layers[l],
        false,
      )
      message('✓ Binding applied · u to undo')
    }
    open('Edit binding', h('p', layers[l] + ' / ' + keyName(old) + ' · Key ' + (i + 1), 'help-text'), form)
    sync()
  }
  function choose(i) {
    selected = i
    if (testing) typeKey(labels()[i], i)
    else if (chapter === 1 || chapter === 2) {
      if (chapter === 1) tapSwitch()
      sync()
    } else edit(i)
  }
  function toggleTest() {
    testing = !testing
    if (testing) typed = ''
    note = ''
    preview(-1)
    sync()
  }
  function typeKey(label, i) {
    if (label === '▽') label = map.keys[0][i]
    if (label === 'BSPC' || label === 'BACKSPACE') typed = typed.slice(0, -1)
    else if (label === 'ESC') typed = ''
    else
      typed +=
        { SPACE: ' ', TAB: '  ', ENTER: '↵ ', '−': '-' }[label] ??
        (label.length === 1 ? label.toLowerCase() : '[' + label + ']')
    typed = typed.slice(-120)
    readout()
  }
  function begin(i, token) {
    note = ''
    activeKey = { i, token, before: selected }
    selected = i
    board.press(i, true)
    const label = labels()[i]
    const hold = map.holds[layer][i] || (label.startsWith('MO ') ? layers[+label.at(-1)] : null)
    if (hold && token !== 'demo' && chapter !== 1 && chapter !== 2)
      holdTimer = setTimeout(() => {
        held = i
        if (layers.includes(hold)) heldLayer = layers.indexOf(hold)
        else if (testing) typed += '[' + hold + ']'
        else message(hold + ' held', 800)
        sync()
      }, 235)
    sync()
  }
  function finish(token, apply, withPointer = false) {
    if (!activeKey || token !== activeKey.token) return
    clearTimeout(holdTimer)
    const i = activeKey.i,
      isTap = held < 0
    if (!apply) selected = activeKey.before
    activeKey = undefined
    held = -1
    heldLayer = undefined
    board.press(i, false)
    if (apply && isTap && !withPointer && testing) typeKey(labels()[i], i)
    sync()
    return apply && isTap
  }
  function runFlash() {
    testing = false
    flash = true
    mode = 'BUILD'
    note = ''
    board.flash()
    const started = performance.now()
    const frame = () => {
      const f = Math.min(1, (performance.now() - started) / 2150)
      $('.mode').textContent = f < 0.38 ? 'BUILD' : 'FLASH'
      const blocks = Math.round(f * 12)
      test.replaceChildren(
        h('span', f < 0.38 ? 'Building ' : 'Flashing ', 'amber'),
        h('span', '█'.repeat(blocks) + '░'.repeat(12 - blocks), 'green'),
        ' ' + Math.floor(100 * f) + '%',
      )
      if (f >= 1) {
        clearInterval(flashTimer)
        flash = false
        mode = 'NORMAL'
        board.refresh()
        message('✓ Keyboard updated · USB demo', 3800)
        sync()
      }
    }
    sync()
    frame()
    flashTimer = setInterval(frame, 45)
  }
  const actions = {
    catalog: () => library(h, open, repo),
    assistant,
    download,
    layouts,
    save,
    undo,
    history: showHistory,
    edit: () => edit(selected),
    test: toggleTest,
    flash: runFlash,
    preset: () => preset(map.preset === 'QWERTY' ? 'Dvorak' : 'QWERTY'),
    find: () => search(false),
    commands: () => search(true),
    help,
  }
  function invoke(action) {
    if (flash && !['download', 'help', 'assistant', 'catalog'].includes(action)) return
    if (activeKey) finish(activeKey.token, false)
    if (action !== 'test') testing = false
    preview(-1)
    sync()
    actions[action]()
  }
  function search(command) {
    const field = h('input', '')
    field.placeholder = command ? 'Type a command…' : 'Find a key…'
    field.ariaLabel = field.placeholder
    const results = h('div', '', 'results')
    const commands = [
      'edit',
      'assistant',
      'layouts',
      'save',
      'undo',
      'history',
      'test',
      'flash',
      'download',
      'help',
    ]
    function filter() {
      const filter = field.value.toLowerCase().replace(/^:/, '')
      const options = []
      if (command) {
        commands
          .filter((v) => v.includes(filter))
          .forEach((v) =>
            options.push(
              button(
                ':' + v,
                () => {
                  close()
                  invoke(v)
                },
                'option',
              ),
            ),
          )
      } else {
        labels().forEach((value, i) => {
          if (keyName(value).toLowerCase().includes(filter)) {
            const b = button(keyName(value), () => edit(i), 'option')
            b.append(h('small', 'Key ' + (i + 1)))
            options.push(b)
          }
        })
      }
      results.replaceChildren(...(options.length ? options : [h('p', 'No matches', 'help-text')]))
    }
    field.oninput = filter
    field.onkeyup = (e) => {
      if (e.key === 'Enter') results.querySelector('button')?.click()
    }
    field.onkeydown = (e) => {
      if (e.key === 'Enter') e.preventDefault()
      if (e.key === 'ArrowDown') {
        e.preventDefault()
        results.querySelector('button')?.focus()
      }
    }
    filter()
    open(command ? 'Command' : 'Find on ' + layers[layer], field, results)
  }
  function help() {
    const table = h('div', '', 'shortcuts')
    for (const [shortcut, title] of [
      ['Click / Enter', 'Edit selected key'],
      ['← ↑ ↓ →', 'Move selection'],
      ['0 1 2', 'Switch layer'],
      ['Hold Space', 'Preview Lower on the default map'],
      ['/', 'Find a key'],
      [':', 'Run a command'],
      ['u', 'Undo edit'],
      ['Esc', 'Close panel or leave Test'],
    ])
      table.append(h('kbd', shortcut), h('span', title))
    open(
      'Keyboard shortcuts',
      table,
      h(
        'p',
        'Explore a sample Corne. Save stores a copy locally. Update Keyboard simulates a flash without accessing USB.',
        'help-text',
      ),
      button(
        'Test the keymap',
        () => {
          close()
          invoke('test')
        },
        'primary',
      ),
    )
  }

  $$('[data-action]').forEach((b) => (b.onclick = () => invoke(b.dataset.action)))
  $$('[data-layer]').forEach(
    (b) =>
      (b.onclick = () => {
        if (!flash) setLayer(+b.dataset.layer)
      }),
  )
  function move(direction) {
    const from = keys[selected]
    const x = (k) => k.x + k.side * 3.94
    const score = (k) => {
      const dx = x(k) - x(from),
        dy = k.y - from.y
      const [along, across] = { Left: [-dx, dy], Right: [dx, dy], Up: [dy, dx], Down: [-dy, dx] }[direction]
      return along < 0.54 ? Infinity : along + Math.abs(across) * 2
    }
    const candidate = [...keys].sort((a, b) => score(a) - score(b))[0]
    if (Number.isFinite(score(candidate))) selected = candidate.i
    board.focus(selected)
    sync()
  }
  const keyCodes = {
    Space: 39,
    Backspace: 38,
    Enter: 39,
    ShiftLeft: 24,
    ControlLeft: 12,
    Semicolon: 22,
    Quote: 23,
    Comma: 33,
    Period: 34,
    Minus: 35,
  }
  const byCode = (code) => (code.startsWith('Key') ? base.indexOf(code.slice(-1)) : (keyCodes[code] ?? -1))
  window.addEventListener('keydown', (e) => {
    if (modal.open || flash || e.ctrlKey || e.altKey || e.metaKey) return
    if (e.repeat) {
      if (activeKey?.token === e.code) e.preventDefault()
      return
    }
    if ($('.studio').getBoundingClientRect().bottom < innerHeight * 0.28) return
    const key = e.key
    if (key === 'Escape' && testing) return toggleTest()
    if (
      (key === 'Enter' || key === ' ') &&
      e.target.closest('button,a') &&
      !testing &&
      !(key === ' ' && e.target.closest('.key'))
    )
      return
    if (!testing) {
      const command = { '?': 'help', '/': 'find', ':': 'commands', u: 'undo', Enter: 'edit' }[key]
      if (command) {
        e.preventDefault()
        return invoke(command)
      }
      if (['0', '1', '2'].includes(key)) {
        e.preventDefault()
        return setLayer(+key)
      }
      if (key.startsWith('Arrow')) {
        e.preventDefault()
        return move(key.slice(5))
      }
    }
    const i = byCode(e.code)
    if (i < 0) return
    e.preventDefault()
    if (!activeKey) begin(i, e.code)
    else if (testing && i !== activeKey.i) typeKey(labels()[i], i)
  })
  window.addEventListener('keyup', (e) => finish(e.code, true))
  window.addEventListener('blur', () => {
    if (activeKey) finish(activeKey.token, false)
  })
  modal.addEventListener('close', () => preview(-1))
  let pulseTimer, exampleTimer
  $('#signal-info').onclick = () => {
    if (flash || activeKey || layer !== 0) return
    begin(39, 'example')
    clearTimeout(exampleTimer)
    exampleTimer = setTimeout(() => finish('example', false), 1900)
  }

  function tapSwitch() {
    if (activeKey || flash) return
    begin(selected, 'demo')
    clearTimeout(pulseTimer)
    pulseTimer = setTimeout(() => finish('demo', false), 210)
  }
  $('#pulse').onclick = tapSwitch
  sync()
  return {
    cue() {
      if (activeKey) finish(activeKey.token, false)
      testing = false
      layer = 0
      selected = 39
      note = ''
      preview(-1)
      sync()
    },
    sample() {
      if (!activeKey && !flash && layer === 0) begin(39, 'story')
    },
    release() {
      finish('story', false)
    },
    update() {
      if (!flash) runFlash()
    },
    tapSwitch,
    scroll(value, step) {
      board.travel(value)
      if (chapter === step) return
      finish('example', false)
      chapter = step
      preview(-1)
      sync()
    },
  }
}
