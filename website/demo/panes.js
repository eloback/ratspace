// Link the nearest opposing pane edges, redrawing only during movement.
function trackConnections(desktop, links) {
  const edges = links.map(([selector, from, to]) => ({
    path: desktop.querySelector(selector), workspace: from.closest('.workspace'), from, to
  }))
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
      for (const { path, workspace, from, to } of edges) {
        if (!workspace.inert) connect(path, from, to)
      }
      const transitions = desktop.getAnimations({ subtree: true })
      if (transitions.some(a => ['top', 'left', 'width', 'height', 'transform'].includes(a.transitionProperty))) drawLinks()
    })
  }
  new ResizeObserver(drawLinks).observe(desktop)
  return drawLinks
}

// Share pointer, touch and keyboard movement between interactive desktops.
function enablePaneDragging(desktop, drawLinks, onFocus) {
  function raise(pane) {
    onFocus(pane)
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
    const prefix = desktop.classList.contains('overview') ? '--overview-' : '--'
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
  desktop.addEventListener('keydown', event => {
    if (!event.target.matches('.strip, .pane') || desktop.classList.contains('tiled')) return
    const delta = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[event.key]
    if (!delta) return
    event.preventDefault()
    const pane = event.target.closest('.pane')
    move(pane, pane.offsetLeft + 25 * delta[0], pane.offsetTop + 25 * delta[1])
  })
  return raise
}
