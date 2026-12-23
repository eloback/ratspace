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

  const intro = { title: title.textContent, text: copy.textContent }
  const stories = [
    {
      title: 'Two views.',
      text: 'Alt + Space takes the same panes from a tiled layout to a free canvas. The overlay shows your tabs, status and links between panes.'
    },
    {
      title: 'A window in a pane.',
      text: 'Launch Firefox from a shell and its Wayland window takes that pane’s place. Alt + Enter reveals the terminal underneath.'
    },
    {
      title: 'Linked tools.',
      text: 'Explorer sends the selected file to Preview. Each runs in its own process and draws Ratatui cells directly, without a shell.'
    },
    {
      title: 'Shells and cells.',
      text: 'One shell runs the dev server. The other launched Firefox. Each has a pseudoterminal (PTY), and fux-vt turns its output into cells.'
    },
    {
      title: 'One workspace.',
      text: 'The multiplexer tracks tabs, pane layouts and focus. Scripts can inspect and control that same workspace through a local Unix socket.'
    },
    {
      title: 'One frame.',
      text: 'ratatui-smithay turns cells into pixels. Smithay combines them with Wayland surfaces in a window or directly on a Linux TTY.'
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

  const leaders = element('g', { class: 'leaders' })
  svg.append(leaders)
  const layers = [...list.children].map((button, index) => {
    const plane = svg.querySelector('#' + button.getAttribute('aria-controls'))
    const glass = element('rect', {
      width: 900, height: 540, rx: 10, fill: '#17283e', 'fill-opacity': .48, 'stroke-width': 2
    })
    plane.prepend(glass)
    const line = element('line', { x2: 1000, y2: (index + .5) * 840 / stories.length, 'stroke-width': 1.5 })
    const dot = element('circle', { r: 5 })
    leaders.append(line, dot)
    button.onclick = () => go(index)
    const flat = plane.classList.contains('internal') ? 0 : 1
    return { plane, glass, line, dot, button, flat, detail: plane.querySelector('.detail') }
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
    copy.textContent = story.text
    if (index < 0 && motion.matches) copy.textContent += ' Scroll to pull it apart.'
    section.querySelector('.layer-count').textContent = stories[index] ? `0${index + 1} / 0${layers.length}` : ''
    layers.forEach(({ button }, i) => button.setAttribute('aria-pressed', index === i))
    prev.hidden = index < 0
    next.textContent = index < 0 ? 'Explore layers ↓' : index > last ? 'Replay ↑' : '↓'
    next.setAttribute('aria-label', stories[index] ? 'Next layer' : next.textContent)
    section.querySelector('.more').hidden = index <= last
  }

  // Tilt a 900 × 540 desktop around its center. Project the connector dots
  // with the same matrix so each callout stays on its sheet as it moves.
  function draw(progress) {
    const spread = smooth(Math.min(progress, 1 - progress) / .16)
    const cursor = clamp((progress - start) / span) * last
    const index = spread < .65 ? (progress < .5 ? -1 : last + 1) : Math.round(cursor)
    describe(index)
    const labels = smooth((spread - .5) * 2)
    list.style.opacity = leaders.style.opacity = labels
    list.style.visibility = labels ? 'visible' : 'hidden'
    sky.style.opacity = 1 - spread
    const cos = Math.cos(.29 * spread)
    const sin = Math.sin(.29 * spread)
    const tilt = 1 - .51 * spread
    const origin = compact.matches ? 450 : 600 - 150 * spread
    const flatZoom = compact.matches ? 1.07 : 1.32
    layers.forEach(({ plane, glass, detail, line, dot, flat }, i) => {
      const depth = i - last / 2
      const zoom = flatZoom * (1 - spread) + (.89 - .014 * depth) * spread
      const a = cos * zoom
      const c = sin * zoom
      const b = -c * tilt
      const d = a * tilt
      const x = origin - a * 450 - c * 270
      const distance = i - cursor
      const focus = smooth((.78 - Math.abs(distance)) / .56)
      const lift = (smooth((distance + 1) / 2) - .5) * 82
      const y = 270 - b * 450 - d * 270 + (depth * 74 + lift + (last / 2 - cursor) * 13) * spread
      plane.setAttribute('transform', `matrix(${a} ${b} ${c} ${d} ${x} ${y})`)
      const dim = distance < 0 ? .22 : .39
      plane.style.opacity = flat * (1 - spread) + (dim + (1 - dim) * focus) * spread
      if (detail) detail.style.opacity = focus * spread
      glass.style.opacity = spread
      glass.setAttribute('stroke', i === index ? '#ffca76' : '#829bba')
      const px = 50 + a * 900 + c * 340 + x
      const py = 150 + b * 900 + d * 340 + y
      line.setAttribute('x1', px)
      line.setAttribute('y1', py)
      line.setAttribute('stroke', i === index ? '#ffca76' : '#516884')
      dot.setAttribute('cx', px)
      dot.setAttribute('cy', py)
      dot.setAttribute('fill', i === index ? '#ffca76' : '#94abc7')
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
