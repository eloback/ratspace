(() => {
  const section = document.querySelector('#architecture')
  const stage = section.querySelector('.arch-stage')
  const svg = section.querySelector('.stack')
  const list = section.querySelector('.layer-list')
  const sky = svg.querySelector('.skyline')
  const prev = section.querySelector('.arch-prev')
  const next = section.querySelector('.arch-next')
  const title = section.querySelector('h2')
  const copy = section.querySelector('.layer-copy')
  const compact = matchMedia('(max-width: 900px)')
  const motion = matchMedia('(min-height: 600px) and (prefers-reduced-motion: no-preference)')

  const intro = { title: title.textContent, text: copy.innerHTML }
  const stories = [
    {
      title: 'Two views.',
      text: 'Switch to Space to spread your tiled panes across an endless canvas. The lines show which panes share data.'
    },
    {
      title: 'A window in a pane.',
      text: 'Firefox opens in the pane that launched it. Switch between the browser and its shell without leaving the pane.'
    },
    {
      title: 'Linked tools.',
      text: 'Explorer sends the selected file’s path to Preview. Both run as separate processes and draw their own <a href="https://ratatui.rs/">Ratatui</a> cells.'
    },
    {
      title: 'Shells and cells.',
      text: 'Each shell has a pseudoterminal (PTY). The <a href="https://docs.rs/fux-vt/latest/fux_vt/">fux-vt</a> parser turns its output into a grid of styled characters.'
    },
    {
      title: 'One workspace.',
      text: 'The multiplexer manages tabs, layouts and focus. The CLI controls them through a local Unix socket.'
    },
    {
      title: 'One frame.',
      text: 'ratatui-smithay turns cells into pixels. <a href="https://github.com/Smithay/smithay">Smithay</a> combines them with app surfaces in a window or on a Linux TTY.'
    }
  ]
  const outro = {
    title: 'Back together.',
    text: 'Open a terminal, launch a browser and link your first component.'
  }

  function element(tag, attributes) {
    const node = document.createElementNS(svg.namespaceURI, tag)
    for (const [key, value] of Object.entries(attributes)) node.setAttribute(key, value)
    return node
  }

  const stack = svg.firstElementChild
  const layers = [...list.children].map((button, index) => {
    const plane = svg.querySelector('#' + button.getAttribute('aria-controls'))
    const glass = element('rect', {
      width: 900, height: 540, rx: 10, fill: '#17283e', 'fill-opacity': .48, 'stroke-width': 2
    })
    plane.prepend(glass)
    const leader = element('g', { class: 'leaders' })
    const line = element('line', { x2: 950, y2: (index + .5) * 840 / stories.length - 150, 'stroke-width': 1.5 })
    const dot = element('circle', { r: 5 })
    leader.append(line, dot)
    plane.after(leader)
    button.onclick = () => go(index)
    const flat = plane.classList.contains('internal') ? 0 : 1
    return { plane, glass, leader, line, dot, button, flat, detail: plane.querySelector('.detail') }
  })

  const last = layers.length - 1
  const start = .17
  const span = 1 - 2 * start
  const clamp = n => Math.min(1, Math.max(0, n))
  function smooth(n) {
    const t = clamp(n)
    return t * t * (3 - 2 * t)
  }

  let active
  function describe(index) {
    if (active === index) return
    active = index
    const story = stories[index] ?? (index < 0 ? intro : outro)
    section.toggleAttribute('data-layer', !!stories[index])
    title.textContent = story.title
    copy.innerHTML = story.text
    if (index < 0 && motion.matches) copy.append(' Scroll to pull it apart.')
    section.querySelector('.layer-count').textContent = stories[index] ? `0${index + 1} / 0${layers.length}` : ''
    // Keep annotations from neighboring sheets behind the one being read.
    for (const { plane, leader } of layers.toReversed()) stack.append(plane, leader)
    if (layers[index]) stack.append(layers[index].plane, layers[index].leader)
    layers.forEach(({ button, glass, line, dot }, i) => {
      button.setAttribute('aria-pressed', index === i)
      glass.setAttribute('stroke', i === index ? '#ffca76' : '#829bba')
      line.setAttribute('stroke', i === index ? '#ffca76' : '#516884')
      dot.setAttribute('fill', i === index ? '#ffca76' : '#94abc7')
    })
    prev.hidden = index < 0
    next.textContent = index < 0 ? 'Explore layers ↓' : index > last ? 'Replay ↑' : '↓'
    next.setAttribute('aria-label', stories[index] ? 'Next layer' : next.textContent)
    section.querySelector('.more').hidden = index <= last
  }

  // Tilt a 900 × 540 desktop around its center. Project the connector dots
  // with the same matrix so each callout stays on its sheet as it moves.
  function draw(progress) {
    const spread = smooth(Math.min(progress, 1 - progress) / .16)
    // Hold each sheet still while reading, then ease to the next one.
    const position = clamp((progress - start) / span) * last
    const base = Math.floor(position)
    const cursor = base + smooth((position - base - .24) / .52)
    const index = spread < .65 ? (progress < .5 ? -1 : last + 1) : Math.round(cursor)
    describe(index)
    const labels = smooth((spread - .5) * 2)
    list.style.opacity = labels
    list.style.visibility = labels ? 'visible' : 'hidden'
    sky.style.opacity = 1 - spread
    // Keep the sheets nearly parallel. Open a gap above and below the one
    // being read so its neighbors stay visible as the focus moves.
    const reading = smooth((Math.min(progress, 1 - progress) - .10) / .07)
    const origin = compact.matches ? 450 : 600 - 150 * spread
    const flatZoom = compact.matches ? 1.07 : 1.32
    layers.forEach(({ plane, glass, detail, leader, line, dot, flat }, i) => {
      const depth = i - last / 2
      const distance = i - cursor
      const focus = smooth((.85 - Math.abs(distance)) / .70)
      const selected = focus * reading
      const tilt = 1 - .53 * spread + .30 * selected
      const angle = .16 * spread - .11 * selected
      const zoom = flatZoom * (1 - spread) + .89 * spread + .09 * selected
      const a = Math.cos(angle) * zoom
      const c = Math.sin(angle) * zoom
      const b = -c * tilt
      const d = a * tilt
      const x = origin - a * 450 - c * 270
      const lift = (smooth((distance + 1) / 2) - .5) * (120 + 154 * reading)
      const y = 270 - b * 450 - d * 270 + (depth * 54 + lift) * spread
      plane.setAttribute('transform', `matrix(${a} ${b} ${c} ${d} ${x} ${y})`)
      const dim = .43
      plane.style.opacity = flat * (1 - spread) + (dim + (1 - dim) * focus) * spread
      if (detail) detail.style.opacity = focus * spread
      glass.style.opacity = spread
      glass.setAttribute('fill-opacity', .48 + .52 * selected)
      leader.style.opacity = labels * (i === index ? 1 : 1 - reading)
      const anchor = 330 + (depth * 66 - 60) * selected
      const px = a * 900 + c * anchor + x
      const py = b * 900 + d * anchor + y
      line.setAttribute('x1', px)
      line.setAttribute('y1', py)
      dot.setAttribute('cx', px)
      dot.setAttribute('cy', py)
    })
  }

  // The middle two thirds of the scroll select a layer. The ends open
  // and reassemble the stack. Buttons use exactly the same stops.
  function go(index) {
    const progress = index < 0 ? 0 : index > last ? 1 : start + index / last * span
    if (!motion.matches) {
      draw(progress)
      return
    }
    const rect = section.getBoundingClientRect()
    scrollTo({ top: scrollY + rect.top + progress * (rect.height - stage.offsetHeight) })
  }
  prev.onclick = () => go(active - 1)
  next.onclick = () => go(active > last ? -1 : active + 1)

  let frame, previous
  function update() {
    frame = 0
    const rect = section.getBoundingClientRect()
    const progress = clamp(-rect.top / (rect.height - stage.offsetHeight))
    if (progress !== previous) draw(progress)
    previous = progress
  }
  function queue() {
    if (!frame) frame = requestAnimationFrame(update)
  }
  function configure() {
    section.toggleAttribute('data-scroll', motion.matches)
    cancelAnimationFrame(frame)
    frame = 0
    previous = active = undefined
    if (motion.matches) {
      addEventListener('scroll', queue, { passive: true })
      update()
    } else {
      removeEventListener('scroll', queue)
      draw(0)
    }
  }
  section.setAttribute('data-ready', '')
  compact.addEventListener('change', configure)
  motion.addEventListener('change', configure)
  addEventListener('resize', () => { if (motion.matches) queue() })
  configure()
})()
