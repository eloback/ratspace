(() => {
  const rat = document.querySelector('.astronaut')
  const desktop = document.querySelector('.desktop')
  const architecture = document.querySelector('#architecture')
  const workflow = document.querySelector('.workflow')
  const sponsor = document.querySelector('#sponsor')
  const reduced = matchMedia('(prefers-reduced-motion: reduce)')

  // Points on the desktop, relative to its top left. The rat stays in the
  // viewport when the tour pauses or the user moves to another section.
  const route = {
    terminal: [.71, .55, -22],
    split: [.86, .69, 16],
    space: [.70, .29, -23],
    browser: [.53, .04, -32],
    explore: [.24, -.01, -12],
    preview: [.38, -.03, 10],
    arrange: [.65, -.01, 20],
    agent: [.87, .21, 12],
    costs: [.81, .10, -14],
    tested: [.66, .05, -20],
    return: [.79, -.02, 6],
    play: [.94, -.035, 14]
  }

  function destination() {
    const box = desktop.getBoundingClientRect()
    const width = document.documentElement.clientWidth
    const height = innerHeight
    const size = Math.min(104, box.width * .15)
    if (box.bottom > Math.min(height * .32, box.height)) {
      const [x, y, angle] = route[desktop.dataset.stage] ?? route.play
      return [box.left + box.width * x, box.top + box.height * y, angle, size]
    }

    const arch = architecture.getBoundingClientRect()
    if (arch.bottom > height * .6) {
      const frame = architecture.querySelector('.arch-frame').getBoundingClientRect()
      const progress = Math.max(0, Math.min(1, -arch.top / Math.max(1, arch.height - height)))
      const clearance = Math.max(26, frame.top - 20)
      return [frame.left + frame.width * (.83 - progress * .53), frame.top - 44,
        -22 + progress * 34, Math.min(size * .74, clearance)]
    }
    const heart = sponsor.getBoundingClientRect()
    if (heart.top < height * .65) {
      return [width / 2 + Math.min(width * .32, 230), heart.top + 65, -18, size * .88]
    }
    const panes = workflow.getBoundingClientRect()
    return [panes.right - panes.width * .08, panes.top + panes.height * .12, 12, size * .72]
  }

  // Retarget a single spring, preserving its position and velocity even on
  // skip, replay and anchor jumps. CSS handles the drift once it settles.
  let position, target, frame, last
  const velocity = [0, 0, 0, 0]
  function fly(now) {
    const dt = Math.max(0, Math.min((now - last) / 1000, .032))
    last = now
    let moving = false
    for (let i = 0; i < position.length; i++) {
      const distance = target[i] - position[i]
      velocity[i] += (36 * distance - 12 * velocity[i]) * dt
      position[i] += velocity[i] * dt
      if (Math.abs(distance) > .05 || Math.abs(velocity[i]) > .1) moving = true
    }
    const [x, y, angle, size] = position
    rat.style.translate = `${x}px ${y}px`
    rat.style.rotate = angle + 'deg'
    rat.style.scale = size / 112
    rat.hidden = false
    frame = moving ? requestAnimationFrame(fly) : 0
  }
  function follow() {
    if (reduced.matches || desktop.dataset.stage === 'waiting') {
      rat.hidden = true
      cancelAnimationFrame(frame)
      frame = 0
      return
    }
    target = destination()
    const inset = target[3] / 2 + 8
    target[1] = Math.max(inset, Math.min(innerHeight - inset, target[1]))
    position ??= [...target]
    if (!frame) {
      last = performance.now()
      frame = requestAnimationFrame(fly)
    }
  }
  new MutationObserver(follow).observe(desktop, { attributes: true, attributeFilter: ['data-stage'] })
  addEventListener('scroll', follow, { passive: true })
  addEventListener('resize', follow)
  reduced.addEventListener('change', follow)
  follow()
})()
