(() => {
  const demo = document.querySelector('.demo')
  const desktop = demo.querySelector('.desktop')
  const client = desktop.querySelector('.client')
  const server = desktop.querySelector('.server')
  const explorer = desktop.querySelector('.explorer')
  const reader = desktop.querySelector('.reader')
  const agent = desktop.querySelector('.agent')
  const meter = desktop.querySelector('.costs')
  const tabs = [...desktop.querySelectorAll('.deck-bar [aria-controls]')]
  const workspaces = tabs.map(tab => document.getElementById(tab.getAttribute('aria-controls')))
  const allPanes = desktop.querySelector('.all-panes')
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
    ['agent', 1900, 'Alt + T', 'Ask Codex to add a moon'],
    ['costs', 1550, 'Alt + C', 'Follow the session cost'],
    ['tested', 1450, '', 'Codex runs the tests'],
    ['return', 1650, 'Alt + 1', 'See the moon in Firefox'],
    ['overview', 1400, 'Alt + F', 'See both tabs in Space'],
    ['play', 0, '', 'Drag panes or pick a tab.']
  ]
  const end = steps.length - 1
  const startsAt = name => steps.findIndex(([stage]) => stage === name)
  let step = -1
  let visible = false
  let timer
  let deadline
  let remaining = 0
  let activeTab = 0
  let overview = false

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

  function showTabs() {
    const tiled = desktop.classList.contains('tiled')
    const showAll = overview && !tiled
    desktop.classList.toggle('overview', showAll)
    allPanes.hidden = tiled || step < startsAt('overview')
    allPanes.setAttribute('aria-pressed', showAll)
    tabs.forEach((tab, i) => {
      tab.setAttribute('aria-pressed', !showAll && i === activeTab)
      workspaces[i].inert = !showAll && i !== activeTab
    })
    drawLinks()
  }

  function toggleOverview() {
    overview = !overview
    showTabs()
  }

  function toggleView() {
    const tiled = desktop.classList.toggle('tiled')
    desktop.querySelector('.view-name').textContent = tiled ? 'Multiplexer' : 'Space'
    view.textContent = tiled ? 'Enter Space' : 'Tile panes'
    hint.textContent = tiled ? 'Switch tabs below.' : steps[end][3]
    showTabs()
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
    tabs[1].hidden = index < startsAt('agent')
    activeTab = !tabs[1].hidden && index < startsAt('return') ? 1 : 0
    overview = index >= startsAt('overview')
    meter.setAttribute('aria-hidden', index < startsAt('costs'))
    if (stage === 'costs' || stage === 'tested' || ready) {
      meter.querySelector('.body').innerHTML = stage === 'costs'
        ? costs('0.02', 2400, 360) : costs('0.08', 6200, 1800)
    }
    client.classList.toggle('updated', index >= startsAt('return'))
    view.hidden = !ready
    action.textContent = ready ? 'Replay ↻' : 'Try it ↗'
    hint.textContent = label
    if (key) {
      const shortcut = document.createElement('kbd')
      shortcut.textContent = key
      hint.prepend(shortcut)
    }
    showTabs()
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
  const costLink = desktop.querySelector('.cost-link')
  function connect(path, from, to) {
    if (to.getAttribute('aria-hidden') === 'true') {
      path.removeAttribute('d')
      return
    }
    const dx = to.offsetLeft - from.offsetLeft
    const dy = to.offsetTop - from.offsetTop
    // Positions are workspace-local, but the visible edges scale with the camera.
    const a = from.getBoundingClientRect()
    const b = to.getBoundingClientRect()
    const side = dx >= a.width || -dx >= b.width
    if (!side && dy < a.height && -dy < b.height) {
      path.removeAttribute('d')
      return
    }
    const x = from.offsetLeft + a.width * (side ? Number(dx > 0) : .5)
    const y = from.offsetTop + a.height * (side ? .5 : Number(dy > 0))
    const u = to.offsetLeft + b.width * (side ? Number(dx < 0) : .5)
    const v = to.offsetTop + b.height * (side ? .5 : Number(dy < 0))
    const bend = side ? `H${(x + u) / 2}V${v}H${u}` : `V${(y + v) / 2}H${u}V${v}`
    path.setAttribute('d', `M${x} ${y}${bend}`)
  }
  let frame
  function drawLinks() {
    if (frame) return
    frame = requestAnimationFrame(() => {
      frame = 0
      if (desktop.classList.contains('tiled')) return
      if (!workspaces[1].inert) connect(costLink, agent, meter)
      if (!workspaces[0].inert) {
        connect(serverLink, server, explorer)
        connect(fileLink, explorer, reader)
      }
      const transitions = desktop.getAnimations({ subtree: true })
      if (transitions.some(a => ['top', 'left', 'width', 'height', 'transform'].includes(a.transitionProperty))) drawLinks()
    })
  }
  new ResizeObserver(drawLinks).observe(desktop)

  function raise(pane) {
    activeTab = workspaces.indexOf(pane.closest('.workspace'))
    desktop.querySelector('.front')?.classList.remove('front')
    pane.classList.add('front')
    pane.style.zIndex = ++order
  }
  function move(pane, x, y) {
    const width = desktop.clientWidth
    const height = desktop.clientHeight
    const rect = pane.getBoundingClientRect()
    const left = Math.max(0, Math.min(x, width - rect.width))
    const top = Math.max(0, Math.min(y, height * .93 - rect.height))
    const prefix = overview ? '--overview-' : '--'
    pane.style.setProperty(prefix + 'left', left / width * 100 + '%')
    pane.style.setProperty(prefix + 'top', top / height * 100 + '%')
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
  desktop.onfocusin = event => {
    const pane = event.target.closest('.pane')
    if (pane) raise(pane)
  }
  desktop.onkeydown = event => {
    if (event.altKey && event.key === 'f' && !allPanes.hidden) {
      event.preventDefault()
      if (!event.repeat) toggleOverview()
      return
    }
    if (event.altKey && ['1', '2'].includes(event.key)) {
      event.preventDefault()
      tabs[Number(event.key) - 1].click()
      return
    }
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
  tabs.forEach((tab, i) => {
    tab.onclick = () => {
      activeTab = i
      overview = false
      showTabs()
      tab.focus({ preventScroll: true })
    }
  })
  agent.querySelector('button').onclick = () => {
    showBrowser(true)
    raise(client)
    tabs[0].click()
  }
  client.querySelector('button').onclick = () => showBrowser(!client.classList.contains('show-app'))
  allPanes.onclick = toggleOverview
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
