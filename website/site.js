const $ = selector => document.querySelector(selector)

// Render at the desktop's twinkle cadence. Keep the sky still when the tab is hidden.
const sky = $('#stars')
const ctx = sky.getContext('2d')
const reduced = matchMedia('(prefers-reduced-motion: reduce)')
let stars = []
let timer

function paint() {
  const phase = performance.now() / 1200
  ctx.clearRect(0, 0, sky.width, sky.height)
  for (const { x, y, size, offset, speed } of stars) {
    ctx.globalAlpha = .44 + .34 * Math.sin(offset + phase * speed)
    ctx.fillStyle = size === 3 ? '#ffcd82' : '#9ebadc'
    ctx.fillRect(x, y, size, size)
    if (size === 3) {
      ctx.fillRect(x + 1, y - 3, 1, 9)
      ctx.fillRect(x - 3, y + 1, 9, 1)
    }
  }
}

function resize() {
  sky.width = innerWidth
  sky.height = innerHeight
  stars = Array.from({ length: Math.min(700, sky.width * sky.height / 3900) }, () => ({
    x: Math.floor(Math.random() * sky.width),
    y: Math.floor(Math.random() * sky.height),
    size: Math.random() > .955 ? 3 : Math.random() > .8 ? 2 : 1,
    offset: Math.random() * Math.PI * 2,
    speed: .5 + Math.random()
  }))
  paint()
}

function twinkle() {
  clearInterval(timer)
  if (!document.hidden && !reduced.matches) timer = setInterval(paint, 150)
}

resize()
twinkle()
addEventListener('resize', resize)
reduced.addEventListener('change', twinkle)
document.addEventListener('visibilitychange', twinkle)

// Small interactive version of examples/launch-demo.sh
const approve = $('#approve')
const initial = approve.innerHTML
approve.onclick = () => {
  const ready = $('.scene').classList.toggle('ready')
  $('.launch-state').textContent = ready ? 'Done' : 'Blocked'
  $('.launch-detail').textContent = ready ? 'Payload in orbit' : 'Waiting for approval'
  $('.build-state').textContent = ready ? '100%' : '75%'
  $('.last-check').textContent = ready ? '✓' : '○'
  approve.innerHTML = ready ? 'Liftoff! <span>Replay ↻</span>' : initial
}

const shots = [...document.querySelectorAll('.choices a')]
const modal = $('dialog')
const zoom = $('#zoom')
let current = 0

function select(index) {
  current = (index + shots.length) % shots.length
  const shot = shots[current]
  $('.choices [aria-current]').removeAttribute('aria-current')
  shot.setAttribute('aria-current', 'true')
  $('#caption').textContent = shot.dataset.caption
  zoom.href = $('dialog a').href = shot.href
  $('#shot').src = $('dialog img').src = shot.href
  $('#shot').alt = $('dialog img').alt = shot.dataset.caption
}

shots.forEach((shot, i) => {
  shot.onclick = event => {
    if (event.ctrlKey || event.metaKey || event.shiftKey) return
    event.preventDefault()
    select(i)
  }
})
zoom.onclick = event => {
  if (event.ctrlKey || event.metaKey || event.shiftKey) return
  event.preventDefault()
  select(current)
  modal.showModal()
}
modal.onclick = event => {
  if (event.target === modal) modal.close()
}
document.querySelectorAll('[data-step]').forEach(button => {
  button.onclick = () => select(current + Number(button.dataset.step))
})
document.addEventListener('keydown', event => {
  if (event.ctrlKey || event.altKey || event.metaKey || event.repeat) return
  if (modal.open || $('#components').contains(event.target)) {
    if (event.key === 'ArrowRight') select(current + 1)
    if (event.key === 'ArrowLeft') select(current - 1)
  } else if (event.key.toLowerCase() === 'y' && approve.getBoundingClientRect().bottom > 0) {
    approve.click()
  }
})
