(() => {
  const demo = document.querySelector('.demo')
  const desktop = demo.querySelector('.desktop')
  const client = desktop.querySelector('.client')
  const server = desktop.querySelector('.server')
  const explorer = desktop.querySelector('.explorer')
  const reader = desktop.querySelector('.reader')
  const files = [...explorer.querySelectorAll('button')]
  const view = demo.querySelector('.view-switch')
  const action = demo.querySelector('.demo-action')
  const hint = demo.querySelector('.demo-hint')
  const reduced = matchMedia('(prefers-reduced-motion: reduce)')

  const steps = [
    ['terminal', 2000, '', 'Start a dev server'],
    ['split', 1800, 'Alt + N', 'Split the terminal'],
    ['space', 1000, 'Alt + Space', 'Switch to Space'],
    ['browser', 1100, '', 'Open Firefox in its pane'],
    ['explore', 1350, 'Alt + E', 'Browse the project'],
    ['preview', 1250, 'P', 'Preview the selected file'],
    ['arrange', 1100, '', 'Arrange the panes'],
    ['play', 0, '', 'Drag panes or pick a file.']
  ]
  const end = steps.length - 1
  const startsAt = name => steps.findIndex(([stage]) => stage === name)
  let step = -1
  let visible = false
  let timer
  let deadline
  let remaining = 0

  function showBrowser(show) {
    client.classList.toggle('show-app', show)
    const button = client.querySelector('button')
    button.title = (show ? 'Reveal terminal' : 'Show Firefox') + ' · Alt + Enter'
    button.setAttribute('aria-label', button.title)
  }

  function selectFile(index) {
    files.forEach((file, i) => file.setAttribute('aria-pressed', i === index))
    reader.querySelector('.strip span').textContent = 'Preview · ' + files[index].textContent
    reader.querySelectorAll('.body > div').forEach((page, i) => { page.hidden = index !== i })
    if (!reduced.matches) {
      desktop.querySelector('.file-link').animate([
        { stroke: '#ffca76', strokeWidth: 3 }, { stroke: '#94aec9', strokeWidth: 1.4 }
      ], 450)
    }
  }

  function toggleView() {
    const tiled = desktop.classList.toggle('tiled')
    desktop.querySelector('.view-name').textContent = tiled ? 'Multiplexer' : 'Space'
    view.textContent = tiled ? 'Enter Space' : 'Tile panes'
    hint.textContent = tiled ? 'Pick a file to preview.' : steps[end][3]
    drawLinks()
  }

  function advance(index) {
    const [stage, duration, key, label] = steps[index]
    const ready = index === end
    step = index
    desktop.dataset.stage = stage
    desktop.inert = !ready
    desktop.querySelector('.view-name').textContent = ['Terminal', 'Multiplexer'][index] ?? 'Space'
    explorer.setAttribute('aria-hidden', index < startsAt('explore'))
    reader.setAttribute('aria-hidden', index < startsAt('preview'))
    client.classList.toggle('can-toggle', ready)
    showBrowser(index >= startsAt('browser'))
    demo.toggleAttribute('data-flying', !ready)
    view.hidden = !ready
    action.textContent = ready ? 'Replay ↻' : 'Try it ↗'
    hint.textContent = label
    if (key) {
      const shortcut = document.createElement('kbd')
      shortcut.textContent = key
      hint.prepend(shortcut)
    }
    drawLinks()
    remaining = duration
    schedule()
  }

  // The tour runs once, only while the desktop is on screen.
  function schedule() {
    clearTimeout(timer)
    const paused = document.hidden || !visible
    demo.toggleAttribute('data-paused', paused)
    if (!paused && step >= 0 && step < end) {
      deadline = performance.now() + remaining
      timer = setTimeout(() => advance(step + 1), remaining)
    }
  }
  function visibility() {
    if (deadline) remaining = Math.max(0, deadline - performance.now())
    deadline = undefined
    schedule()
  }

  // Link the nearest opposing edges. Draw only during movement.
  const serverLink = desktop.querySelector('.server-link')
  const fileLink = desktop.querySelector('.file-link')
  function connect(path, from, to) {
    if (to.getAttribute('aria-hidden') === 'true') {
      path.removeAttribute('d')
      return
    }
    const dx = to.offsetLeft - from.offsetLeft
    const dy = to.offsetTop - from.offsetTop
    const side = dx >= from.offsetWidth || -dx >= to.offsetWidth
    if (!side && dy < from.offsetHeight && -dy < to.offsetHeight) {
      path.removeAttribute('d')
      return
    }
    const x = from.offsetLeft + from.offsetWidth * (side ? Number(dx > 0) : .5)
    const y = from.offsetTop + from.offsetHeight * (side ? .5 : Number(dy > 0))
    const u = to.offsetLeft + to.offsetWidth * (side ? Number(dx < 0) : .5)
    const v = to.offsetTop + to.offsetHeight * (side ? .5 : Number(dy < 0))
    const bend = side ? `H${(x + u) / 2}V${v}H${u}` : `V${(y + v) / 2}H${u}V${v}`
    path.setAttribute('d', `M${x} ${y}${bend}`)
  }
  let frame
  function drawLinks() {
    if (frame) return
    frame = requestAnimationFrame(() => {
      frame = 0
      if (desktop.classList.contains('tiled')) return
      connect(serverLink, server, explorer)
      connect(fileLink, explorer, reader)
      if (desktop.getAnimations({ subtree: true }).some(a => a instanceof CSSTransition)) drawLinks()
    })
  }
  new ResizeObserver(drawLinks).observe(desktop)

  function raise(pane) {
    desktop.querySelector('.front')?.classList.remove('front')
    pane.classList.add('front')
    pane.style.zIndex = ++order
  }
  function move(pane, x, y) {
    const width = desktop.clientWidth
    const height = desktop.clientHeight
    const left = Math.max(0, Math.min(x, width - pane.offsetWidth))
    const top = Math.max(0, Math.min(y, height * .93 - pane.offsetHeight))
    pane.style.setProperty('--left', left / width * 100 + '%')
    pane.style.setProperty('--top', top / height * 100 + '%')
    drawLinks()
  }
  let order = 0
  let drag
  desktop.onpointerdown = event => {
    const pane = event.target.closest('.pane')
    if (!pane || !event.isPrimary || event.button !== 0) return
    raise(pane)
    if (desktop.classList.contains('tiled')) return
    drag = { pane, id: event.pointerId, x: event.clientX, y: event.clientY, left: pane.offsetLeft, top: pane.offsetTop }
    // Preserve clicks on files and Firefox until the pointer starts moving.
    event.target.setPointerCapture(event.pointerId)
  }
  desktop.onpointermove = event => {
    if (drag?.id !== event.pointerId) return
    const dx = event.clientX - drag.x
    const dy = event.clientY - drag.y
    if (!drag.pane.classList.contains('dragging')) {
      if (Math.hypot(dx, dy) < 5) return
      drag.pane.classList.add('dragging')
      drag.pane.setPointerCapture(event.pointerId)
    }
    move(drag.pane, drag.left + dx, drag.top + dy)
  }
  desktop.onpointerup = desktop.onpointercancel = event => {
    if (drag?.id !== event.pointerId) return
    drag.pane.classList.remove('dragging')
    drag = null
  }
  desktop.onfocusin = event => raise(event.target.closest('.pane'))
  desktop.onkeydown = event => {
    if (event.altKey && (event.key === ' ' || (event.key === 'Enter' && client.contains(event.target)))) {
      event.preventDefault()
      if (event.repeat) return
      if (event.key === ' ') toggleView()
      else showBrowser(!client.classList.contains('show-app'))
      return
    }
    if (!event.target.matches('.strip') || desktop.classList.contains('tiled')) return
    const delta = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[event.key]
    if (!delta) return
    event.preventDefault()
    const pane = event.target.closest('.pane')
    move(pane, pane.offsetLeft + 25 * delta[0], pane.offsetTop + 25 * delta[1])
  }
  files.forEach((file, i) => { file.onclick = () => selectFile(i) })
  client.querySelector('button').onclick = () => showBrowser(!client.classList.contains('show-app'))
  view.onclick = toggleView
  action.onclick = () => {
    if (step < end) return advance(end)
    if (desktop.classList.contains('tiled')) toggleView()
    for (const pane of desktop.querySelectorAll('.pane')) {
      pane.removeAttribute('style')
      pane.classList.remove('front')
    }
    selectFile(2)
    advance(0)
  }

  new IntersectionObserver(([entry]) => {
    visible = entry.isIntersecting
    visibility()
  }).observe(demo)
  document.addEventListener('visibilitychange', visibility)
  reduced.addEventListener('change', () => { if (reduced.matches && step < end) advance(end) })
  // Wait for the landing page splash before starting the first command.
  const splash = document.querySelector('.splash').getAnimations()[0]
  function start() {
    if (step === -1) advance(reduced.matches ? end : 0)
  }
  if (splash) splash.finished.then(start, start)
  else start()
})()
