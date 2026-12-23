import { platform } from './downloads.mjs'
const select = (selector) => document.querySelector(selector)
const menu = select('.mobile')
function toggle(open) {
  menu.setAttribute('aria-expanded', String(open))
  select('nav').classList.toggle('open', open)
}
menu.onclick = () => toggle(menu.getAttribute('aria-expanded') !== 'true')
select('nav').onclick = () => toggle(false)
document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && menu.getAttribute('aria-expanded') === 'true') {
    toggle(false)
    menu.focus()
  }
})

async function recommend() {
  const data = navigator.userAgentData
  let details = {}
  try {
    details = (await data?.getHighEntropyValues?.(['architecture', 'bitness'])) || {}
  } catch {
    /* The browser can withhold architecture hints. */
  }
  const key = platform({
    ua: navigator.userAgent,
    os: data?.platform,
    arch: details.architecture,
    bits: details.bitness,
    mobile: data?.mobile,
    touch: navigator.maxTouchPoints,
  })
  const link = select('[data-build="' + key + '"]')
  if (link) {
    link.classList.add('recommended')
    select('#primary').href = link.href
    const name = link.querySelector('strong').textContent
    select('#primary span').textContent = 'Download for ' + name
    select('#advice').textContent =
      link.querySelector('small').textContent + ' · Free alpha · AGPL-3.0'
  } else {
    select('#others').hidden = true
    select('#primary span').textContent =
      key === 'mac' ? 'Choose your Mac' : 'See desktop downloads'
    if (key === 'mac') {
      select('#download-tip').textContent =
        'Open the Apple menu and choose About This Mac. Select Apple silicon for an M-series chip or Intel for an Intel processor.'
    }
  }
}
recommend()

const stage = select('#stage')
const reduced = matchMedia('(prefers-reduced-motion: reduce)')
if (!reduced.matches && !navigator.connection?.saveData) {
  const observer = new IntersectionObserver(([entry]) => {
    if (!entry.isIntersecting) return
    observer.disconnect()
    import('./scene.js')
      .then(({ mount }) => mount(stage, reduced))
      .catch(() => {
        select('#still').style.opacity = '1'
        select('#pause').hidden = true
      })
  })
  observer.observe(stage)
}
