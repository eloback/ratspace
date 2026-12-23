(() => {
  const section = document.querySelector('#architecture')
  const stage = section.querySelector('.arch-stage')
  const svg = section.querySelector('.stack')
  const list = section.querySelector('.layer-list')
  const prev = section.querySelector('.arch-prev')
  const next = section.querySelector('.arch-next')
  const title = section.querySelector('h2')
  const copy = section.querySelector('.layer-copy')
  const motion = matchMedia('(min-height: 600px) and (prefers-reduced-motion: no-preference)')

  const intro = { title: title.textContent, text: copy.innerHTML }
  const stories = [
    {
      title: 'Two views.',
      text: 'Press Alt + Space to spread your tiled panes out on a canvas. The lines show which panes share data.'
    },
    {
      title: 'A window in a pane.',
      text: 'Firefox opens in the pane that launched it. Press Alt + Enter to switch between the window and its shell.'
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

  const layers = [...list.children].map((button, index) => {
    const plane = svg.querySelector('#' + button.getAttribute('aria-controls'))
    button.onclick = () => go(index)
    return { plane, button }
  })
  const last = layers.length - 1
  const start = .17
  const span = 1 - 2 * start

  let active
  function describe(index) {
    if (active === index) return
    active = index
    const story = stories[index] ?? (index < 0 ? intro : outro)
    section.toggleAttribute('data-layer', !!stories[index])
    title.textContent = story.title
    copy.innerHTML = story.text
    if (index < 0 && motion.matches) copy.append(' Scroll to explore each layer.')
    section.querySelector('.layer-count').textContent = stories[index] ? `0${index + 1} / 0${layers.length}` : ''
    layers.forEach(({ button, plane }, i) => {
      button.setAttribute('aria-pressed', index === i)
      plane.classList.toggle('selected', index === i)
    })
    prev.hidden = index < 0
    next.textContent = index < 0 ? 'Explore layers ↓' : index > last ? 'Replay ↑' : '↓'
    next.setAttribute('aria-label', stories[index] ? 'Next layer' : next.textContent)
    section.querySelector('.more').hidden = index <= last
  }

  // Every layer shares the desktop’s coordinates. Scroll and buttons select
  // the same stops, with CSS fading the contents in place.
  function go(index) {
    const progress = index < 0 ? 0 : index > last ? 1 : start + index / last * span
    if (!motion.matches) {
      describe(index)
      return
    }
    const rect = section.getBoundingClientRect()
    scrollTo({ top: scrollY + rect.top + progress * (rect.height - stage.offsetHeight), behavior: 'instant' })
  }
  prev.onclick = () => go(active - 1)
  next.onclick = () => go(active > last ? -1 : active + 1)

  let frame
  function update() {
    frame = 0
    const rect = section.getBoundingClientRect()
    const progress = -rect.top / (rect.height - stage.offsetHeight)
    const index = Math.round((progress - start) / span * last)
    describe(Math.max(-1, Math.min(last + 1, index)))
  }
  function queue() {
    if (!frame) frame = requestAnimationFrame(update)
  }
  function configure() {
    section.toggleAttribute('data-scroll', motion.matches)
    cancelAnimationFrame(frame)
    frame = 0
    active = undefined
    if (motion.matches) {
      addEventListener('scroll', queue, { passive: true })
      update()
    } else {
      removeEventListener('scroll', queue)
      describe(-1)
    }
  }
  section.setAttribute('data-ready', '')
  motion.addEventListener('change', configure)
  addEventListener('resize', () => { if (motion.matches) queue() })
  configure()
})()
