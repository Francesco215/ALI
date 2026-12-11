import * as T from 'three'
import { lights, chassis, cap, cable, legend, electronics } from './objects.js'
import { keys } from './layout.js'

export function createRenderer(canvas, gl) {
  const renderer = new T.WebGLRenderer({ canvas, context: gl, alpha: true, antialias: true })
  // A motion pass at a smaller resolution keeps software WebGL responsive.
  // Resting frames always use the high-quality buffer.
  const info = gl.getExtension('WEBGL_debug_renderer_info')
  const software =
    info && /swiftshader|llvmpipe|software/i.test(gl.getParameter(info.UNMASKED_RENDERER_WEBGL))
  const ratio = Math.min(Math.max(window.devicePixelRatio || 1, 1.8), 2)
  const scene = new T.Scene()
  const camera = new T.OrthographicCamera(-1, 1, 1, -1, 0.1, 100)
  camera.position.z = 30
  lights(scene)
  const desk = new T.Group()
  scene.add(desk)
  const shells = {},
    pcbs = [],
    boards = {},
    screens = [],
    caps = []
  for (const side of [-1, 1]) {
    const group = new T.Group()
    desk.add(group)
    boards[side] = group
    const shell = new T.Group()
    group.add(shell)
    shells[side] = shell
    screens.push(chassis(shell, side))
    pcbs.push(electronics(group, side))
    keys.filter((k) => k.side === side).forEach((k) => (caps[k.i] = cap(group, k)))
  }
  const wire = new T.Group()
  desk.add(wire)
  const updateCord = cable(wire)
  // Software implementations pay for each covered fragment. Shade the
  // moving, opaque pieces at the vertices there and keep full PBR at rest.
  const quick = []
  if (software)
    scene.traverse((node) => {
      const standard = node.material
      if (!standard?.isMeshStandardMaterial) return
      const light = new T.ShaderMaterial({
        uniforms: { tint: { value: standard.color }, letters: { value: standard.map } },
        vertexColors: standard.vertexColors,
        defines: standard.map ? { LEGEND: 1 } : {},
        vertexShader: `
        varying vec3 vLight;
        varying vec2 uv0;
        uniform vec3 tint;
        void main(){
          vec3 n=normal;
          vec4 pos=vec4(position,1.);
          vec3 base=tint;
          #ifdef USE_INSTANCING
            n=mat3(instanceMatrix)*n;
            pos=instanceMatrix*pos;
          #endif
          #ifdef USE_INSTANCING_COLOR
            base*=instanceColor;
          #endif
          #ifdef USE_COLOR
            base*=color;
          #endif
          n=normalize(normalMatrix*n);
          vec3 soft=vec3(.32,.275,.384)
            +max(0.,dot(n,vec3(-.427,.64,.64)))*vec3(.69,.60,.50)
            +max(0.,dot(n,vec3(.76,.30,.60)))*vec3(.17,.18,.33)
            +max(0.,dot(n,vec3(-.80,-.4,.4)))*vec3(.27,.12,.07)
            +max(0.,dot(n,vec3(.15,.88,-.44)))*vec3(.26,.17,.4);
          vLight=base*soft+vec3(.095,.076,.065)*pow(max(0.,dot(n,vec3(-.236,.354,.905))),20.);
          uv0=uv;
          gl_Position=projectionMatrix*modelViewMatrix*pos;
        }`,
        fragmentShader: `
        varying vec3 vLight;
        varying vec2 uv0;
        uniform sampler2D letters;
        void main(){
          vec3 color=vLight;
          #ifdef LEGEND
            color*=texture2D(letters,uv0).rgb;
          #endif
          gl_FragColor=vec4(color,1.);
          #include <colorspace_fragment>
        }`,
      })
      quick.push({ node, standard, light })
    })
  const green = new T.Color('#9ece6a'),
    emphasis = new T.Color('#e1edff')
  return {
    resize(w, h) {
      renderer.setPixelRatio(ratio)
      renderer.setSize(w, h, false)
    },
    draw(pose, states, animate) {
      const quality = software && animate ? Math.min(0.69, 850 / pose.w) : ratio
      if (renderer.getPixelRatio() !== quality) renderer.setPixelRatio(quality)
      const { cx, cy, w, h, size } = pose
      camera.left = -cx / size
      camera.right = (w - cx) / size
      camera.top = cy / size
      camera.bottom = (cy - h) / size
      camera.updateProjectionMatrix()
      desk.rotation.x = pose.tilt
      desk.position.y = pose.y
      for (const side of [-1, 1]) {
        const half = boards[side],
          { x, y, a } = pose[side]
        half.position.set(x, y, 0)
        half.rotation.z = a
        shells[side].position.z = pose.caseZ
        shells[side].getObjectByName('occlusion').material.opacity = 1 - pose.open * 0.99
        shells[side].visible = pose.burst < 0.84
        shells[side].rotation.x = -pose.burst * 0.42
      }
      wire.visible = pose.gap < 8
      if (wire.visible) updateCord(boards[-1], pose.gap, pose.signal)
      for (const draw of pcbs) draw(pose, states)
      for (const update of screens) update(pose.gap, pose.success)
      for (const k of keys) {
        const { z, active, wave, label, over } = states[k.i],
          key = caps[k.i]
        const part = states[k.i]
        key.visible = part.scale > 0.002
        if (!key.visible) continue
        key.position.set(k.x + part.dx, k.y + part.dy, z)
        key.rotation.set(part.rx, part.ry, k.angle + part.rz)
        key.scale.setScalar(part.scale)
        const mat = key.material
        mat.color
          .copy(key.userData.rest)
          .lerp(green, active ? 1 : wave)
          .lerp(emphasis, over ? 0.33 : 0)
        mat.map = legend(label)
      }
      if (animate)
        for (const { node, standard, light } of quick) {
          light.uniforms.letters.value = standard.map
          node.material = light
        }
      renderer.render(scene, camera)
      if (animate) for (const { node, standard } of quick) node.material = standard
    },
  }
}
