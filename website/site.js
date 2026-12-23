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

// The examples replay small, local snapshots of a workspace. Each step updates
// the terminal and both of its connected components together.
function worktrees(selected) {
  return '<strong>Git worktrees</strong>\n\n' + ['main', 'fix/expiry'].map((item, i) =>
    `<span class="row${i === selected ? ' selected' : ''}">${item}</span>`
  ).join('')
}

function processes(children) {
  return `<strong>PID   Name   Memory</strong>\n\n9421  npm     42 MB\n${children}`
}

function ports(listeners) {
  return `<strong>Local listeners</strong>\n\n${listeners}`
}

function files(output, entries) {
  return {
    files: Object.keys(entries),
    steps: Object.entries(entries).map(([name, text]) => [
      output, null, `<strong>${name}</strong>\n\n${text}`
    ])
  }
}

function activity(task, percent, detail) {
  return `<strong>${task}</strong>\n\n${percent}%<div class="progress" style="--value:${percent}%"></div>${detail}`
}

function costs(price, input, output) {
  return `<strong>Codex</strong><div class="cost" style="--value:${100 * output / (input + output)}%">≈ $${price}</div>Input   ${input} tokens\nOutput  ${output} tokens`
}

const examples = {
  review: {
    command: 'gh pr checkout 42',
    caption: 'Select a file in Explorer to update Preview.',
    ...files("Switched to 'fix/expiry'", {
      'src/session.rs': 'fn expired(age: u32)\n    -> bool {\n  age >= MAX_AGE\n}',
      'tests/session.rs': '#[test]\nfn expires() {\n  <b>assert!</b>(expired(60))\n}',
      'CHANGELOG.md': '<b>Unreleased</b>\n\n✓ End stale sessions\n✓ Test the age limit'
    })
  },
  agent: {
    command: 'codex "Fix expired sessions"',
    caption: 'Track progress and estimated session costs.',
    steps: [
      ['Reading src/session.rs', activity('Review code', 20, 'Reading session.rs'), costs('0.02', 2400, 360)],
      ['Editing the expiry check', activity('Fix expiry', 65, 'Editing session.rs'), costs('0.08', 6200, 1800)],
      ['All tests passed', activity('Run tests', 100, '<b>✓ 42 tests passed</b>'), costs('0.12', 8900, 3200)]
    ]
  },
  server: {
    command: 'npm run dev',
    caption: 'Match each listening port to the process that opened it.',
    steps: [
      ['Starting API…', processes('9430  node    56 MB'), ports('Waiting for server…')],
      ['API listening on :3000', processes('<b>9430  node    81 MB</b>'), ports('<b>:3000  node  9430</b>')],
      ['Web app ready on :5173', processes('9430  node    81 MB\n<b>9442  vite   129 MB</b>'), ports(':3000  node  9430\n<b>:5173  vite  9442</b>')]
    ]
  },
  reports: {
    command: './ci.sh --reports',
    caption: 'Select a build artifact to read the report.',
    ...files('Wrote 3 reports', {
      'tests.json': '{\n  "passed": <b>42</b>,\n  "failed": <b>0</b>\n}',
      'coverage.json': '{\n  "lines": <b>98.6</b>,\n  "branches": <b>92.4</b>\n}',
      'report.md': '<b>Build succeeded</b>\n\n✓ 42 tests passed\n✓ 98.6% lines covered'
    })
  },
  branches: {
    command: './test-branches.sh',
    caption: 'Test the fix without leaving your main branch.',
    steps: [
      ['Testing main…', worktrees(0), activity('main', 50, 'Running session tests')],
      ['Testing fix/expiry…', worktrees(1), activity('fix/expiry', 75, 'Checking the fix')],
      ['Hotfix ready', worktrees(1), activity('fix/expiry', 100, '<b>✓ 42 tests passed</b>')]
    ]
  }
}

const play = $('#play')
const modal = $('dialog')
const zoom = $('#zoom')
let example, step, playback
let playing = !reduced.matches
let visible = false

function showStep(index) {
  step = index % example.steps.length
  const [output, source, result] = example.steps[step]
  $('.command .body div').textContent = output
  if (example.files) {
    document.querySelectorAll('.source button').forEach((button, i) =>
      button.setAttribute('aria-pressed', step === i)
    )
  } else {
    $('.source .body').innerHTML = source
  }
  $('.result .body').innerHTML = result
  if (!visible || reduced.matches) return
  document.querySelectorAll('.signals use').forEach((line, i) => {
    const short = example.files && i === 1
    line.animate([
      { strokeDashoffset: 0, opacity: 0 },
      { opacity: 1, offset: .08 },
      { opacity: 1, offset: .92 },
      { strokeDashoffset: -1, opacity: 0 }
    ], { duration: short ? 210 : 480, delay: short ? 480 : 0 })
  })
}

function schedule() {
  clearInterval(playback)
  if (playing && visible && !document.hidden && !modal.open) {
    playback = setInterval(() => showStep(step + 1), 3000)
  }
  play.textContent = playing ? 'Ⅱ' : '▶'
  play.setAttribute('aria-label', playing ? 'Pause example' : 'Play example')
}

function select(button) {
  $('.examples [aria-pressed=true]').setAttribute('aria-pressed', false)
  button.setAttribute('aria-pressed', true)
  example = examples[button.dataset.example]
  const [source, result] = button.querySelector('small').textContent.split(' + ')
  $('.source .strip span').textContent = source
  $('.result .strip span').textContent = result
  if (example.files) {
    const list = $('.source .body')
    list.innerHTML = '<strong>~/orbit</strong>\n'
    example.files.forEach((name, i) => {
      const file = document.createElement('button')
      file.className = 'row'
      file.textContent = name
      file.onclick = () => seek(i)
      list.append(file)
    })
  }
  $('.command strong').textContent = example.command
  $('#example-caption').textContent = example.caption
  zoom.href = `components/${source.toLowerCase()}.png`
  document.querySelectorAll('.workflow .second').forEach(line =>
    line.setAttribute('href', example.files ? '#next' : '#fork')
  )
  showStep(0)
  schedule()
}

document.querySelectorAll('.examples button').forEach(button => {
  button.onclick = () => select(button)
})
play.onclick = () => {
  playing = !playing
  schedule()
}
function seek(index) {
  playing = false
  showStep(index)
  schedule()
}
$('#step').onclick = () => seek(step + 1)
select($('.examples [aria-pressed=true]'))
new IntersectionObserver(([entry]) => {
  visible = entry.isIntersecting
  schedule()
}, { threshold: .35 }).observe($('.workflow'))
document.addEventListener('visibilitychange', schedule)
reduced.addEventListener('change', () => {
  playing = !reduced.matches
  schedule()
})

const shots = ['Space', 'Picker', 'Explorer', 'Preview', 'Activity', 'Costs', 'Processes', 'Ports', 'Artifacts', 'Worktrees']
let current

function showShot(index) {
  current = (index + shots.length) % shots.length
  const name = shots[current]
  const file = current === 0 ? 'flight-deck' : name.toLowerCase()
  $('dialog img').src = $('dialog a').href = `components/${file}.png`
  $('dialog img').alt = `Ratspace — ${name}`
  $('dialog a').textContent = `${name} · Download PNG`
}

zoom.onclick = event => {
  if (event.ctrlKey || event.metaKey || event.shiftKey) return
  event.preventDefault()
  showShot(shots.indexOf($('.source .strip span').textContent))
  modal.showModal()
  schedule()
}
modal.onclose = schedule
modal.onclick = event => {
  if (event.target === modal) modal.close()
}
document.querySelectorAll('[data-step]').forEach(button => {
  button.onclick = () => showShot(current + Number(button.dataset.step))
})
document.addEventListener('keydown', event => {
  if (event.ctrlKey || event.altKey || event.metaKey || event.repeat) return
  if (modal.open) {
    if (event.key === 'ArrowRight') showShot(current + 1)
    if (event.key === 'ArrowLeft') showShot(current - 1)
  } else if (event.key.toLowerCase() === 'y' && approve.getBoundingClientRect().bottom > 0) {
    approve.click()
  }
})
