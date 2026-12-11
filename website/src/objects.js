import { mark, paintKey } from './wings.js'
import { outline, drawPCB } from './matrix'
import * as T from 'three'
import { RoundedBoxGeometry } from 'three/addons/geometries/RoundedBoxGeometry.js'
import { keys } from './layout.js'

// All dimensions are in key pitches. Z is the height above the desk.
function mesh(parent, geo, material, x = 0, y = 0, z = 0) {
  const part = new T.Mesh(geo, material)
  parent.add(part)
  part.position.set(x, y, z)
  return part
}
function plastic(color, roughness = 0.54, metalness = 0) {
  return new T.MeshStandardMaterial({ color, roughness, metalness })
}
function rounded(group, w, h, d, r, mat, x, y, z) {
  return mesh(group, new RoundedBoxGeometry(w, h, d, 3, r), mat, x, y, z)
}

export function lights(scene) {
  function light(color, intensity, x, y, z) {
    const l = new T.DirectionalLight(color, intensity)
    l.position.set(x, y, z)
    scene.add(l)
  }
  scene.add(new T.HemisphereLight(0xfff5ff, 0xd1b7f9, 1.15))
  light(0xfff1de, 2.17, -4, 6, 6)
  light(0xb7c4ff, 1.05, 5, 2, 4)
  light(0xffb697, 0.85, -6, -2, 2)
  light(0xdbc2ff, 1.25, 1, 6, -3)
}

function drawing(w, h, draw) {
  const canvas = document.createElement('canvas')
  canvas.width = w
  canvas.height = h
  draw(canvas.getContext('2d'), w, h)
  const map = new T.CanvasTexture(canvas)
  map.colorSpace = T.SRGBColorSpace
  map.anisotropy = 2
  return map
}

// Rounded-square loft with a rolled edge, slightly dished top and flared skirt.
// Position colors bake the occlusion by adjacent keys into each skirt.
function keyGeometry(h) {
  const positions = [],
    colors = [],
    uv = [],
    indices = []
  const n = 5,
    count = (n + 1) * 4
  const rings = [
    [0.038, 0, 0.115, 0.22],
    [0.013, 0.012, 0.135, 0.27],
    [0.003, 0.033, 0.15, 0.3],
    [0, 0.064, 0.15, 0.22],
    [0.027, 0.255, 0.145, 0.46],
    [0.055, 0.43, 0.14, 0.82],
    [0.065, 0.473, 0.13, 0.93],
    [0.08, 0.503, 0.122, 0.98],
    [0.104, 0.52, 0.11, 1],
    [0.13, 0.528, 0.1, 1],
    [0.16, 0.529, 0.11, 1],
    [0.21, 0.525, 0.14, 1],
    [0.29, 0.515, 0.12, 0.99],
    [0.39, 0.509, 0.065, 0.98],
  ]
  rings.forEach(([inset, z, r, ao], j) => {
    const w = 0.482 - inset,
      d = h * 0.5 - 0.018 - inset
    for (let k = 0; k < 4; k++) {
      const cx = (k === 0 || k === 3 ? 1 : -1) * (w - r),
        cy = (k < 2 ? 1 : -1) * (d - r)
      for (let m = 0; m <= n; m++) {
        const a = ((k + m / n) * Math.PI) / 2
        const x = cx + Math.cos(a) * r,
          y = cy + Math.sin(a) * r
        const idx = positions.length / 3,
          next = j * count + ((idx + 1) % count)
        positions.push(x, y, z)
        uv.push(x + 0.5, y + 0.5)
        colors.push(ao, ao, ao)
        if (j) indices.push(idx - count, next - count, idx, idx, next - count, next)
      }
    }
  })
  const start = positions.length / 3 - count
  for (let i = 1; i < count - 1; i++) indices.push(start, start + i, start + i + 1)
  const g = new T.BufferGeometry()
  for (const [name, data, size] of [
    ['position', positions, 3],
    ['color', colors, 3],
    ['uv', uv, 2],
  ])
    g.setAttribute(name, new T.Float32BufferAttribute(data, size))
  g.setIndex(indices)
  g.computeVertexNormals()
  return g
}
const maps = new Map()
export function legend(label) {
  if (!maps.has(label))
    maps.set(
      label,
      drawing(256, 256, (ctx, w, h) => {
        ctx.fillStyle = 'white'
        ctx.fillRect(0, 0, w, h)
        ctx.textAlign = 'center'
        ctx.textBaseline = 'middle'
        ctx.fillStyle = '#24203e'
        const size = label.length === 1 ? 87 : Math.min(54, Math.round(297 / label.length))
        ctx.font = '720 ' + size + 'px "JetBrains Mono Variable", monospace'
        if (label.startsWith('MO ')) {
          ctx.fillText('MO', 128, 93)
          ctx.fillText(label.slice(-1), 128, 160)
        } else ctx.fillText(label, 128, 132)
      }),
    )
  return maps.get(label)
}
const mainKey = keyGeometry(1),
  bigKey = keyGeometry(1.36)
const palette = ['#a8b1ee', '#e1d8fc', '#dedaf6', '#b9bef5', '#d8ccff', '#adaeed']
export function cap(group, k) {
  const color = k.thumb
    ? '#bcb1ef'
    : k.c === 0
      ? '#bda6eb'
      : palette[(k.c * 2 + k.row + Number(k.side === 1)) % palette.length]
  const mat = plastic(color, 0.49)
  mat.vertexColors = true
  mat.map = legend(k.name)
  const key = mesh(group, k.h > 1 ? bigKey : mainKey, mat, k.x, k.y, 0.505)
  key.rotation.z = k.angle
  key.userData.rest = mat.color.clone()
  return key
}

function plane(group, w, h, z, map, opacity = 1) {
  const mat = new T.MeshBasicMaterial({ map, transparent: true, opacity, depthWrite: false })
  return mesh(group, new T.PlaneGeometry(w, h), mat, 0, 0, z)
}
function softShadow(group, side) {
  // Separate broad penumbra, foot shadows and contact shadows. These move
  // with the board without a real-time shadow pass or a large environment map.
  const shadow = drawing(1024, 768, (c, w, h) => {
    c.translate(w / 2, h / 2)
    c.scale(80, -80)
    for (const [blur, x, y, a] of [
      [43, 0.18, -0.34, 0.59],
      [20, 0.08, -0.24, 0.63],
      [8, 0, -0.12, 0.35],
    ]) {
      c.save()
      c.filter = 'blur(' + blur + 'px)'
      c.fillStyle = 'rgba(6,4,20,' + a + ')'
      c.translate(x, y)
      c.beginPath()
      outline(c, side)
      c.fill()
      c.restore()
    }
  })
  const p = plane(group, 12.8, 9.6, -0.17, shadow)
  p.renderOrder = -5
  const occlusion = drawing(1024, 1024, (c, w, h) => {
    c.translate(w / 2, h / 2)
    c.scale(125, -125)
    c.beginPath()
    outline(c, side)
    c.clip()
    c.filter = 'blur(12px)'
    c.fillStyle = 'rgba(15,9,37,.92)'
    for (const k of keys.filter((k) => k.side === side)) {
      c.save()
      c.translate(k.x + 0.028, k.y - 0.04)
      c.rotate(k.angle)
      c.beginPath()
      c.roundRect(-0.51, -k.h / 2, 1.02, k.h, 0.1)
      c.fill()
      c.restore()
    }
    c.fillRect(-side * 3.06 - 0.46, -0.91, 0.92, 2.49)
  })
  plane(group, 8.192, 8.192, 0.501, occlusion).name = 'occlusion'
}

const OLED = drawing(256, 640, (c, w, h) => {
  const grad = c.createLinearGradient(0, 0, w, h)
  grad.addColorStop(0, '#38334b')
  grad.addColorStop(0.42, '#171326')
  grad.addColorStop(1, '#0e0e1e')
  c.fillStyle = grad
  c.fillRect(0, 0, w, h)
  c.fillStyle = '#cca6ff'
  c.shadowColor = '#9d56ff'
  c.shadowBlur = 5
  c.translate(w / 2, h / 2)
  c.scale(15, 15)
  for (const key of mark) {
    c.save()
    paintKey(c, key)
    c.restore()
  }
})
function cylinder(group, r, h, mat, x, y, z) {
  const obj = mesh(group, new T.CylinderGeometry(r, r, h, 32), mat, x, y, z)
  obj.rotation.x = Math.PI / 2
  return obj
}
const check = drawing(256, 640, (c) => {
  c.fillStyle = '#161b29'
  c.fillRect(0, 0, 256, 640)
  c.beginPath()
  c.moveTo(46, 318)
  c.lineTo(105, 376)
  c.lineTo(211, 261)
  c.strokeStyle = '#bdeb80'
  c.lineWidth = 28
  c.stroke()
})
export function chassis(group, side) {
  softShadow(group, side)
  const shape = new T.Shape()
  outline(shape, side)
  function slice(z, d, b, color) {
    const g = new T.ExtrudeGeometry(shape, {
      depth: d,
      bevelSegments: 3,
      steps: 1,
      bevelSize: b,
      bevelThickness: b,
      curveSegments: 4,
    })
    return mesh(group, g, plastic(color, 0.38, 0.16), 0, 0, z)
  }
  slice(0.129, 0.136, 0.075, '#634580')
  slice(0.32, 0.021, 0.027, '#392756')
  slice(0.392, 0.035, 0.073, '#75538f')
  const s = -side
  const brass = plastic('#ffc18c', 0.27, 0.41)
  const hole = plastic('#422b38')
  for (const [x, y] of [
    [-3.45, -1.54],
    [2.79, 1.79],
    [3.38, 1.79],
    [3.35, -1.14],
    [0.04, -2.27],
  ]) {
    cylinder(group, 0.116, 0.018, hole, x * s, y, 0.506)
    cylinder(group, 0.102, 0.026, brass, x * s, y, 0.53)
    const rim = mesh(group, new T.TorusGeometry(0.081, 0.019, 8, 26), brass, x * s, y, 0.54)
    rim.scale.z = 0.72
    for (const a of [0.2, 1.77]) {
      const slit = mesh(group, new T.BoxGeometry(0.106, 0.025, 0.005), hole, x * s, y, 0.545)
      slit.rotation.z = a
    }
  }
  const rubber = plastic('#ae93c1')
  for (const [x, y] of [
    [-3.05, -1.49],
    [2.68, -2.92],
    [-2.8, 1.25],
    [3, 1.25],
  ]) {
    cylinder(group, 0.28, 0.24, rubber, x * s, y, -0.042)
  }
  rounded(group, 0.91, 2.38, 0.22, 0.102, plastic('#473559'), 3.08 * s, 0.27, 0.603)
  rounded(group, 0.802, 2.22, 0.064, 0.032, plastic('#241c36'), 3.08 * s, 0.27, 0.725)
  const display = mesh(
    group,
    new T.PlaneGeometry(0.72, 2.08),
    new T.MeshBasicMaterial({ map: OLED }),
    3.08 * s,
    0.27,
    0.759,
  )
  if (side === -1) {
    rounded(group, 0.53, 0.27, 0.202, 0.064, plastic('#30223e'), 1.99, 2.166, 0.326)
    rounded(group, 0.403, 0.15, 0.104, 0.04, plastic('#0e0b1c'), 1.99, 2.252, 0.32)
  }
  return (gap, success) => {
    display.material.map = success ? check : OLED
    display.material.color.setScalar(1 - 0.7 * Math.min(1, gap / 0.24))
  }
}

export function cable(parent) {
  const plug = new T.Group()
  parent.add(plug)
  const sleeve = plastic('#b4a1ef', 0.44)
  rounded(plug, 0.42, 0.55, 0.16, 0.048, plastic('#ded9e3', 0.26, 0.5), 0, -0.23, 0)
  rounded(plug, 0.626, 0.825, 0.43, 0.109, sleeve, 0, 0.4, 0)
  rounded(plug, 0.304, 0.35, 0.29, 0.07, sleeve, 0, 0.908, 0)
  const stamp = drawing(128, 128, (c) => {
    c.strokeStyle = c.fillStyle = '#695195'
    c.lineWidth = 7
    c.lineCap = 'round'
    c.beginPath()
    c.moveTo(64, 106)
    c.lineTo(64, 24)
    c.moveTo(64, 84)
    c.lineTo(38, 61)
    c.lineTo(38, 46)
    c.moveTo(64, 68)
    c.lineTo(90, 45)
    c.lineTo(90, 30)
    c.stroke()
    c.beginPath()
    c.arc(64, 103, 10, 0, 7)
    c.fill()
    c.beginPath()
    c.arc(38, 43, 8, 0, 7)
    c.fill()
    c.fillRect(83, 22, 14, 14)
    c.beginPath()
    c.moveTo(64, 5)
    c.lineTo(51, 28)
    c.lineTo(77, 28)
    c.fill()
  })
  const mark = plane(plug, 0.38, 0.414, 0.216, stamp)
  mark.position.y = 0.4
  const cord = mesh(parent, new T.BufferGeometry(), plastic('#9b81d3', 0.45))
  const shadow = mesh(
    parent,
    new T.BufferGeometry(),
    new T.ShaderMaterial({
      transparent: true,
      depthWrite: false,
      vertexShader: `varying vec3 n;
      void main(){ n=normalMatrix*normal; gl_Position=projectionMatrix*modelViewMatrix*vec4(position,1.); }`,
      fragmentShader: `varying vec3 n;
      void main(){ gl_FragColor=vec4(.024,.012,.05,.31*pow(max(0.,n.z),4.)); }`,
    }),
  )
  const pulse = mesh(
    parent,
    new T.SphereGeometry(0.144, 24, 16),
    new T.MeshBasicMaterial({ color: 0xe5fcbf }),
  )
  const glow = new T.Sprite(
    new T.SpriteMaterial({
      map: drawing(96, 96, (c) => {
        const g = c.createRadialGradient(48, 48, 1, 48, 48, 48)
        g.addColorStop(0, '#e1ffbf')
        g.addColorStop(0.28, '#b3ff7e88')
        g.addColorStop(1, '#b3ff7e00')
        c.fillStyle = g
        c.fillRect(0, 0, 96, 96)
      }),
      depthWrite: false,
      blending: T.AdditiveBlending,
    }),
  )
  glow.scale.set(1.05, 1.05, 1)
  pulse.add(glow)
  let last = '',
    curve
  return (half, gap, signal) => {
    const pos = new T.Vector3(1.99, 2.245 + gap, 0.326)
    pos.applyQuaternion(half.quaternion).add(half.position)
    plug.position.copy(pos)
    plug.rotation.z = half.rotation.z
    const id = [pos.x, pos.y, plug.rotation.z].map((a) => a.toFixed(3)).join('/')
    if (id !== last) {
      const offset = (x, y, z = 0) => new T.Vector3(x, y, z).applyQuaternion(plug.quaternion).add(pos)
      curve = new T.CurvePath()
      curve.add(
        new T.CubicBezierCurve3(
          offset(0, 0.94),
          offset(0, 3.96),
          new T.Vector3(1.1, 4.17 + gap, 0.52),
          new T.Vector3(3.42, 4.6 + gap, 0.65),
        ),
      )
      curve.add(
        new T.CubicBezierCurve3(
          new T.Vector3(3.42, 4.6 + gap, 0.65),
          new T.Vector3(7.5, 5.25 + gap, 0.84),
          new T.Vector3(6.6, 8.6 + gap, 1),
          new T.Vector3(6.7, 16, 1),
        ),
      )
      cord.geometry.dispose()
      shadow.geometry.dispose()
      cord.geometry = new T.TubeGeometry(curve, 72, 0.137, 16, false)
      shadow.geometry = new T.TubeGeometry(curve, 72, 0.4, 14, false)
      shadow.position.set(0.065, 0.04, -0.48)
      last = id
    }
    pulse.visible = signal > 0 && signal < 1
    if (pulse.visible) pulse.position.copy(curve.getPoint(0.51 * (1 - signal)))
  }
}

// A separate etched board and a full set of mechanical switches underneath
// the keycaps. Instancing keeps the extra moving parts to a few draw calls.
export function electronics(half, side) {
  const pcb = new T.Group()
  half.add(pcb)
  const shape = new T.Shape()
  outline(shape, side)
  const slab = new T.ExtrudeGeometry(shape, {
    depth: 0.116,
    bevelSegments: 2,
    bevelThickness: 0.014,
    bevelSize: 0.014,
    curveSegments: 5,
  })
  mesh(pcb, slab, plastic('#2e6575', 0.46, 0.1), 0, 0, -0.136)
  const surface = drawing(1536, 1536, (ctx, w, h) => {
    ctx.translate(w / 2, h / 2)
    ctx.scale(w / 8, -h / 8)
    drawPCB(ctx, side)
  })
  const board = plane(pcb, 8, 8, 0, surface)
  board.material.depthWrite = true
  board.material.alphaTest = 0.2
  board.material.transparent = false
  const pins = plastic('#ffcc81', 0.4, 0.28)
  const lower = plastic('#595781')
  const cover = plastic('#b6c1ed', 0.32)
  const collar = plastic('#343251')
  const stems = plastic('#ffffff')
  const pieceList = [
    [0.7, 0.7, 0.12, 0.038, lower, 0, 0, 0.06],
    [0.575, 0.575, 0.23, 0.055, cover, 0, 0, 0.19],
    [0.425, 0.425, 0.046, 0.023, collar, 0, 0, 0.306],
    [0.315, 0.106, 0.2, 0.017, stems, 0, 0, 0.39],
    [0.106, 0.315, 0.2, 0.017, stems, 0, 0, 0.39],
    [0.042, 0.042, 0.215, 0.01, pins, -0.12, 0.183, -0.09],
    [0.042, 0.042, 0.215, 0.01, pins, 0.184, 0.128, -0.09],
  ]
  const groupKeys = keys.filter((k) => k.side === side)
  const dummy = new T.Object3D()
  const pieces = pieceList.map(([w, h, z, r, material, x, y, dz]) => {
    const mesh = new T.InstancedMesh(new RoundedBoxGeometry(w, h, z, 1, r), material, groupKeys.length)
    mesh.frustumCulled = false
    half.add(mesh)
    groupKeys.forEach((k, i) => {
      if (material === stems) mesh.setColorAt(i, new T.Color(k.i === 39 ? '#b8ff65' : '#ce99ff'))
    })
    return { mesh, x, y, dz }
  })
  return (pose, states) => {
    pcb.visible = pose.open > 0.01
    pcb.position.z = pose.pcb
    for (const { mesh, x, y, dz } of pieces) {
      mesh.visible = pose.open > 0.03 && pose.burst < 0.86
      if (!mesh.visible) continue
      groupKeys.forEach((k, i) => {
        const state = states[k.i]
        dummy.position.set(k.x + state.dx * 0.48, k.y + state.dy * 0.48, state.switchZ)
        dummy.rotation.set(state.rx * 0.72, state.ry * 0.72, k.angle + state.rz * 0.6)
        const scale = state.switchScale
        dummy.scale.setScalar(scale)
        dummy.translateX(x * scale)
        dummy.translateY(y * scale)
        dummy.translateZ(dz * scale)
        dummy.updateMatrix()
        mesh.setMatrixAt(i, dummy.matrix)
      })
      mesh.instanceMatrix.needsUpdate = true
    }
  }
}
