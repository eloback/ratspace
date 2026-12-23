(() => {
  const rat = document.querySelector('.astronaut')
  const hero = document.querySelector('.hero')
  const desktop = hero.querySelector('.desktop')
  const architecture = document.querySelector('#architecture')
  const workflow = document.querySelector('.workflow')
  const sponsor = document.querySelector('#sponsor')
  const reduced = matchMedia('(prefers-reduced-motion: reduce)')

  // Travel down the left margin alongside the demo. On narrow screens the
  // same route runs across the empty space above the desktop's left corner.
  const route = {
    terminal: [.16, -12],
    split: [.43, 9],
    space: [.67, 16],
    browser: [.81, 6],
    explore: [.57, -14],
    preview: [.34, -9],
    arrange: [.20, 2],
    agent: [.45, 14],
    costs: [.72, 10],
    tested: [.58, -8],
    return: [.32, -14],
    overview: [.45, 9],
    play: [.19, -6]
  }

  function destination() {
    const box = desktop.getBoundingClientRect()
    const margin = hero.getBoundingClientRect().left
    const height = innerHeight
    // Leave room for the astronaut to tilt and drift without clipping.
    const size = Math.min(108, margin * .72)
    const narrow = size < 34
    const x = margin - Math.min(90, margin / 2)
    if (box.bottom > Math.min(height * .32, box.height)) {
      const [progress, angle] = route[desktop.dataset.stage] ?? route.play
      if (narrow) {
        return [box.left + box.width * (.05 + progress * .23), box.top - 13, angle, 34]
      }
      return [x, box.top + box.height * progress, angle, size]
    }

    const arch = architecture.getBoundingClientRect()
    if (arch.bottom > height * .6) {
      const frame = architecture.querySelector('.arch-frame').getBoundingClientRect()
      const progress = Math.max(0, Math.min(1, -arch.top / Math.max(1, arch.height - height)))
      const angle = -12 + progress * 24
      if (narrow) {
        const clearance = Math.max(26, frame.top - 20)
        return [frame.left + frame.width * (.08 + progress * .22), frame.top - 36, angle, Math.min(44, clearance)]
      }
      return [x, frame.top + frame.height * (.16 + progress * .68), angle, size]
    }
    const heart = sponsor.getBoundingClientRect()
    if (heart.top < height * .65) {
      return [heart.left + heart.width * .18, heart.top + 61, -12, Math.max(42, size)]
    }
    const panes = workflow.getBoundingClientRect()
    if (narrow) return [panes.left + panes.width * .075, panes.top + panes.height * .12, 12, 36]
    return [x, panes.top + panes.height * .35, 8, size]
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
