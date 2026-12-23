import * as T from 'three'
import { RoundedBoxGeometry } from 'three/examples/jsm/geometries/RoundedBoxGeometry.js'

// Draw the same landscape on both displays, independently of network access.
function landscape() {
  const canvas = document.createElement('canvas')
  canvas.width = 1280
  canvas.height = 760
  const ctx = canvas.getContext('2d')
  let seed = 23
  const random = () => (seed = (seed * 16807) % 2147483647) / 2147483647
  function gradient(y, end, ...colors) {
    const g = ctx.createLinearGradient(0, y, 0, end)
    colors.forEach((c, i) => g.addColorStop(i / (colors.length - 1), c))
    return g
  }
  ctx.fillStyle = gradient(0, 490, '#1b3aca', '#6b75ff', '#f095cd', '#ffd18e')
  ctx.fillRect(0, 0, 1280, 760)
  const glow = ctx.createRadialGradient(810, 383, 20, 810, 383, 480)
  glow.addColorStop(0, '#fffada')
  glow.addColorStop(0.32, '#ff9b76cc')
  glow.addColorStop(1, '#ff8cad00')
  ctx.fillStyle = glow
  ctx.fillRect(0, 0, 1280, 760)
  for (let i = 0; i < 170; i++) {
    ctx.fillStyle = 'rgba(255,255,255,' + random() + ')'
    ctx.fillRect(random() * 1280, random() * 258, 2, 2)
  }
  function disc(x, y, r, c) {
    ctx.fillStyle = c
    ctx.beginPath()
    ctx.arc(x, y, r, 0, Math.PI * 2)
    ctx.fill()
  }
  disc(810, 362, 73, '#fff6cd')
  function ridge(points, fill, trees = false) {
    ctx.fillStyle = fill
    ctx.beginPath()
    ctx.moveTo(0, 760)
    let n = 0
    for (let x = 0; x < 1280; x += 2) {
      while (points[n + 1][0] < x) n++
      const [a, b] = points[n],
        [c, d] = points[n + 1]
      const y =
        b +
        ((d - b) * (x - a)) / (c - a) +
        4 * Math.sin(x * 0.08) +
        3 * Math.sin(x * 0.19) +
        random() * 6
      ctx.lineTo(x, y)
      if (trees && random() > 0.48) {
        ctx.lineTo(x + 3, y - 6 - random() * 36)
        ctx.lineTo(x + 7, y + 2)
      }
    }
    ctx.lineTo(1280, 760)
    ctx.fill()
  }
  ridge(
    [
      [0, 320],
      [170, 245],
      [280, 319],
      [365, 295],
      [550, 359],
      [620, 343],
      [795, 430],
      [980, 328],
      [1040, 365],
      [1220, 255],
      [1280, 319],
    ],
    gradient(250, 494, '#9562b5', '#ffac95'),
  )
  ridge(
    [
      [0, 350],
      [200, 320],
      [340, 367],
      [405, 340],
      [580, 422],
      [745, 458],
      [1030, 390],
      [1150, 315],
      [1280, 352],
    ],
    gradient(312, 505, '#433dc3', '#c786cd'),
  )
  ridge(
    [
      [0, 258],
      [200, 375],
      [295, 380],
      [485, 460],
      [650, 495],
      [930, 443],
      [1070, 414],
      [1280, 315],
    ],
    gradient(310, 520, '#162cb0', '#855aca'),
  )
  ridge(
    [
      [0, 315],
      [210, 418],
      [294, 469],
      [590, 540],
      [780, 530],
      [920, 520],
      [1180, 430],
      [1280, 410],
    ],
    gradient(360, 580, '#0c1b79', '#3b44b9'),
    true,
  )
  // Cut a channel through the foreground for the reflection.
  ctx.fillStyle = gradient(480, 760, '#ffba94', '#cb7cce', '#6763ea', '#2537b9')
  ctx.beginPath()
  ctx.moveTo(519, 482)
  ctx.lineTo(1010, 482)
  ctx.lineTo(850, 504)
  ctx.lineTo(1240, 610)
  ctx.lineTo(1280, 760)
  ctx.lineTo(0, 760)
  ctx.lineTo(0, 613)
  ctx.lineTo(700, 504)
  ctx.fill()
  for (let i = 0; i < 800; i++) {
    const y = random() * 278
    const x = 730 + (random() - 0.5) * (140 + 4 * y)
    ctx.fillStyle = Math.abs(x - 810) < random() * (42 + 0.6 * y) ? '#ffefbbe0' : '#ffffff34'
    ctx.fillRect(x, 482 + y, random() * 60, random() * 3)
  }
  ridge(
    [
      [0, 433],
      [118, 495],
      [253, 551],
      [400, 580],
      [580, 671],
      [640, 800],
      [930, 810],
      [1100, 630],
      [1280, 540],
    ],
    gradient(430, 760, '#253893', '#071549'),
    true,
  )
  ctx.fillStyle = '#111947bf'
  ctx.beginPath()
  ctx.roundRect(39, 36, 262, 67, 34)
  ctx.fill()
  disc(76, 69, 10, '#47efb9')
  ctx.fillStyle = 'white'
  ctx.font = '600 32px system-ui,sans-serif'
  ctx.fillText('Connected', 104, 81)
  ctx.save()
  ctx.translate(907, 389)
  ctx.fillStyle = 'white'
  ctx.strokeStyle = '#20244b'
  ctx.lineWidth = 4
  const arrow = new Path2D('M0 0 L13 68 L27 49 L43 75 L55 67 L39 42 L64 40 Z')
  ctx.fill(arrow)
  ctx.stroke(arrow)
  ctx.restore()
  const map = new T.CanvasTexture(canvas)
  map.colorSpace = T.SRGBColorSpace
  map.anisotropy = 4
  return map
}

export function mount(stage, reduced) {
  const renderer = new T.WebGLRenderer({ alpha: true, antialias: true })
  const scene = new T.Scene()
  const camera = new T.OrthographicCamera(-4.85, 4.85, 4.19, -4.19, 0.1, 80)
  camera.position.set(0, 9.55, 21)
  camera.lookAt(0, 2.18, 0)
  scene.add(new T.HemisphereLight(0xffffff, 0x97aeff, 1.85))
  const sun = new T.DirectionalLight(0xfffaff, 2.35)
  sun.position.set(-3, 9, 5)
  scene.add(sun)
  const rig = new T.Group()
  scene.add(rig)
  const metal = new T.MeshStandardMaterial({ color: 0xb9c5e1, metalness: 0.32, roughness: 0.42 })
  const black = new T.MeshStandardMaterial({ color: 0x101837, roughness: 0.44 })
  const trim = new T.MeshStandardMaterial({ color: 0x566388 })
  const wallpaper = new T.MeshBasicMaterial({ map: landscape() })
  const add = (parent, obj, x, y, z) => {
    parent.add(obj)
    obj.position.set(x, y, z)
    return obj
  }
  const box = (p, mat, w, h, d, x, y, z, r = 0.06) =>
    add(p, new T.Mesh(new RoundedBoxGeometry(w, h, d, 3, r), mat), x, y, z)
  const flat = (p, mat, w, h, x, y, z) =>
    add(p, new T.Mesh(new T.PlaneGeometry(w, h), mat), x, y, z)
  function display(p, w, h, d) {
    box(p, metal, w, h, d, 0, 0, 0, 0.12)
    box(p, black, w - 0.04, h - 0.04, 0.115, 0, 0, d / 2, 0.052)
    flat(p, wallpaper, w - 0.23, h - 0.27, 0, 0.022, d / 2 + 0.058)
    box(p, trim, 0.16, 0.023, 0.01, 0, -h / 2 + 0.082, d / 2 + 0.06, 0.004)
  }
  const monitor = add(rig, new T.Group(), 1.57, 0, -1.24)
  monitor.rotation.y = -0.42
  box(monitor, metal, 2.35, 0.14, 1.6, 0, 0.09, 0)
  box(monitor, metal, 0.95, 2, 0.27, 0, 1, -0.23)
  display(add(monitor, new T.Group(), 0, 3.12, 0), 5.92, 3.56, 0.26)

  const laptop = add(rig, new T.Group(), -2.15, 0, 1.1)
  laptop.rotation.y = 0.47
  const lid = add(laptop, new T.Group(), 0, 1.58, -0.22)
  lid.rotation.x = -0.16
  display(lid, 4.32, 2.72, 0.09)
  box(laptop, metal, 4.38, 0.2, 2.88, 0, 0.15, 1.35, 0.095)
  box(laptop, trim, 3.96, 0.022, 1.42, 0, 0.25, 0.85, 0.01)
  const keys = new T.InstancedMesh(new RoundedBoxGeometry(0.231, 0.045, 0.189, 1, 0.016), black, 90)
  laptop.add(keys)
  for (let i = 0; i < 90; i++) {
    const m = new T.Matrix4()
    if (i >= 80 && i <= 84) m.makeScale(1.15, 1, 1)
    keys.setMatrixAt(
      i,
      m.setPosition(((i % 15) - 7) * 0.26, 0.28, 0.296 + Math.floor(i / 15) * 0.22),
    )
  }
  box(laptop, trim, 1.64, 0.012, 0.92, 0, 0.25, 2.12, 0.006)
  box(laptop, metal, 1.61, 0.012, 0.89, 0, 0.253, 2.12, 0.006)
  box(laptop, trim, 0.65, 0.04, 0.015, 0, 0.203, 2.79, 0.007)

  const shadow = new T.ShaderMaterial({
    transparent: true,
    depthWrite: false,
    vertexShader:
      'varying vec2 p;void main(){p=uv*2.-1.;gl_Position=projectionMatrix*modelViewMatrix*vec4(position,1.);}',
    fragmentShader:
      'varying vec2 p;void main(){gl_FragColor=vec4(.11,.19,.45,.34*pow(max(1.-dot(p,p),0.),2.));}',
  })
  flat(laptop, shadow, 6.65, 5.7, 0, 0, 1.5).rotation.x = -Math.PI / 2
  flat(monitor, shadow, 6.2, 4.5, 0, 0, 0.05).rotation.x = -Math.PI / 2

  const vec = (x, y, z) => new T.Vector3(x, y, z)
  const path = new T.CubicBezierCurve3(
    vec(-3.22, 2.51, 0.45),
    vec(-3.95, 5.42, 0.2),
    vec(-1.4, 5.86, -0.9),
    vec(0.1, 4.35, -1.5),
  )
  const line = new T.Line(
    new T.BufferGeometry().setFromPoints(path.getPoints(120)),
    new T.LineDashedMaterial({ color: 0x3654ee, dashSize: 0.105, gapSize: 0.105 }),
  )
  line.computeLineDistances()
  rig.add(line)
  const packets = [0, 1, 2].map(() =>
    add(
      rig,
      new T.Mesh(new T.SphereGeometry(0.08, 20, 12), new T.MeshBasicMaterial({ color: 0x2e50fb })),
      0,
      0,
      0,
    ),
  )
  const canvas = renderer.domElement
  canvas.setAttribute('aria-hidden', 'true')
  stage.append(canvas)
  const still = stage.querySelector('img')
  const button = stage.querySelector('button')
  let active = false,
    paused = false,
    visible = false,
    t = 0,
    x = 0,
    y = 0,
    last = 0,
    frame
  function render(dt) {
    t += dt
    const f = 1 - Math.exp(-6 * dt)
    rig.rotation.y += (0.044 * Math.sin(t * 0.73) + x - rig.rotation.y) * f
    rig.rotation.x += (0.017 * Math.sin(t * 0.84) + y - rig.rotation.x) * f
    packets.forEach((p, i) => path.getPointAt((t * 0.19 + i / 3) % 1, p.position))
    renderer.render(scene, camera)
  }
  function animate(now) {
    if (!active) return
    frame = requestAnimationFrame(animate)
    if (now - last < 31) return
    render(Math.min(0.05, (now - last) / 1000))
    last = now
  }
  function update() {
    cancelAnimationFrame(frame)
    active = !lost && visible && !paused && !document.hidden && !reduced.matches
    if (active) frame = requestAnimationFrame(animate)
    button.hidden = lost || reduced.matches
    button.setAttribute('aria-label', paused ? 'Play animation' : 'Pause animation')
    button.querySelector('path').setAttribute('d', paused ? 'M6 4v16l13-8Z' : 'M9 5v14M15 5v14')
  }
  new ResizeObserver(() => {
    const w = Math.min(1600, Math.round(stage.clientWidth * Math.min(2, devicePixelRatio)))
    renderer.setSize(w, Math.round((w * 950) / 1100), false)
    render(0)
    if (!lost) still.style.opacity = '0'
  }).observe(stage)
  canvas.onpointermove = (e) => {
    const r = canvas.getBoundingClientRect()
    x = ((e.clientX - r.left) / r.width - 0.5) * (e.buttons ? 0.59 : 0.22)
    y = ((e.clientY - r.top) / r.height - 0.5) * 0.16
  }
  canvas.onpointerleave = canvas.onpointerup = () => {
    x = y = 0
  }
  let lost = false
  canvas.addEventListener('webglcontextlost', () => {
    lost = true
    update()
    still.style.opacity = '1'
  })
  canvas.addEventListener('webglcontextrestored', () => {
    lost = false
    render(0)
    still.style.opacity = '0'
    update()
  })
  button.onclick = () => {
    paused = !paused
    update()
  }
  new IntersectionObserver(([entry]) => {
    visible = entry.isIntersecting
    update()
  }).observe(stage)
  reduced.addEventListener('change', update)
  document.addEventListener('visibilitychange', update)
}
