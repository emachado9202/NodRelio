import { build } from 'esbuild'
import { appendFile, readFile, writeFile, mkdir, copyFile, rm } from 'node:fs/promises'

const repo = 'https://github.com/emachado9202/NodRelio'
const url = 'https://emachado9202.github.io/NodRelio/'
const targets = [
  ['win', 'Windows', 'Intel or AMD · x64', 'windows-x86_64.zip'],
  ['apple', 'macOS', 'Apple silicon · ARM64', 'macos-arm64.zip'],
  ['intel', 'macOS', 'Intel · x64', 'macos-x86_64.zip'],
  ['linux', 'Linux', 'Ubuntu 24.04 · x64 · X11', 'linux-x86_64.tar.gz'],
]
const packages = targets.map((t) => 'nodrelio-' + t[3])
const releasePattern = /^v\d+\.\d+\.\d+(-[a-zA-Z0-9.-]+)?$/
let tag = 'v0.1.0-alpha.6'
if (process.env.RELEASES_FILE) {
  const releases = JSON.parse(await readFile(process.env.RELEASES_FILE, 'utf8'))
  const complete = releases.filter(
    (r) =>
      !r.draft &&
      releasePattern.test(r.tag_name) &&
      [...packages, 'SHA256SUMS'].every((name) =>
        r.assets.some((a) => a.name === name && a.state === 'uploaded' && a.size > 0),
      ),
  )
  if (!complete.length) throw Error('No complete public desktop release found')
  tag = complete.sort((a, b) => Date.parse(b.published_at) - Date.parse(a.published_at))[0].tag_name
}
console.log('Building for', tag)
// Describe voice calls only when the linked downloads include them.
const calls = !/^v0\.1\.0-alpha\.[1-6]$/.test(tag)
if (process.env.GITHUB_OUTPUT) await appendFile(process.env.GITHUB_OUTPUT, 'tag=' + tag + '\n')
const release = repo + '/releases/tag/' + tag
const base = repo + '/releases/download/' + tag + '/'
const checksum = base + 'SHA256SUMS'
const assets = targets
  .map(
    ([key, name, info, file], i) =>
      `<a data-build="${key}" href="${base + packages[i]}"><strong>${name}</strong><small>${info}</small><span>Download ${file.endsWith('zip') ? '.zip' : '.tar.gz'} <svg><use href="#down"/></svg></span></a>`,
  )
  .join('\n')

const questions = [
  [
    'Is NodRelio free?',
    'Yes. The app is open source under AGPL-3.0-only. You can connect without an account, subscription or built-in session timer.',
  ],
  [
    'How do I update NodRelio?',
    'Use the same release on both computers. In alpha 5 or later, you can update from the app. Open Settings → Updates to check for a newer release. Download the update and choose Install & restart when you are disconnected. Earlier releases require a manual download.',
  ],
  [
    'Can I reconnect to a recent computer?',
    'Select its card in Recent sessions. The availability indicator shows whether the device responded to the last check. Select the star to keep a favorite handy. Access still requires approval or a configured password.',
  ],
  [
    'Can I connect while I’m away?',
    'Yes, while your computer is awake, signed in and running NodRelio. In Settings, open Access and set up unattended access with a unique passphrase. Choose the permissions carefully. Switch back to Manual to remove password access. Use this alpha only on trusted test devices.',
  ],
  [
    'What happens when I close the window?',
    'Closing ends the current session. In Settings, open General to keep NodRelio in the tray for new requests or start it at sign-in. Choose Quit NodRelio in the tray to stop listening.',
  ],
  [
    'Which permissions do I need?',
    'Check Settings → Permissions on the computer sharing its screen. On macOS, grant Screen Recording for viewing and Accessibility for input. Windows uses your interactive desktop. Linux works best with X11.',
  ],
  [
    'Can someone browse my files?',
    'File transfers require the sender to choose a file and the recipient to choose a destination. Remote keyboard and mouse access is more powerful. A person with that permission can open files through your desktop.',
  ],
]
if (calls)
  questions.splice(-1, 0, [
    'Can we talk during a session?',
    'Yes. Either person can press Call, and the other computer rings and asks to accept. Your microphone turns on only after you accept, or after the other person answers your call. You can mute, hang up and choose a microphone and speaker. Both computers need a release with voice calls.',
  ])
const faq = questions
  .map(([q, a]) => `<details><summary>${q}</summary><p>${a}</p></details>`)
  .join('\n')
const schema = JSON.stringify({
  '@context': 'https://schema.org',
  '@graph': [
    { '@type': 'WebSite', url, name: 'NodRelio', inLanguage: 'en' },
    {
      '@type': 'SoftwareApplication',
      name: 'NodRelio',
      url,
      applicationCategory: 'UtilitiesApplication',
      operatingSystem: ['Windows', 'macOS', 'Linux'],
      softwareVersion: tag.slice(1),
      screenshot: url + 'home.png',
      image: url + 'social.png',
      license: repo + '/blob/main/LICENSE',
      releaseNotes: release,
      description: `Open-source remote desktop, screen sharing${calls ? ', voice calls' : ''} and file transfers in Rust.`,
      downloadUrl: packages.map((name) => base + name),
      offers: { '@type': 'Offer', price: '0', priceCurrency: 'USD' },
    },
    {
      '@type': 'FAQPage',
      mainEntity: questions.map(([name, text]) => ({
        '@type': 'Question',
        name,
        acceptedAnswer: { '@type': 'Answer', text },
      })),
    },
  ],
})
const fields = { repo, url, tag, release, checksum, assets, faq, schema }
const html = (await readFile('index.html', 'utf8'))
  .replace(/{{([#^])calls}}(.*?){{\/calls}}/gs, (_, kind, text) =>
    calls === (kind === '#') ? text : '',
  )
  .replace(/{{(\w+)}}/g, (_, key) => {
    if (!Object.hasOwn(fields, key)) throw Error('Missing field ' + key)
    return fields[key]
  })
await rm('dist', { recursive: true, force: true })
await mkdir('dist')
await writeFile('dist/index.html', html)
await writeFile(
  'dist/sitemap.xml',
  `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"><url><loc>${url}</loc></url></urlset>`,
)
for (const name of ['mark.svg', 'style.css', 'preview.png', 'social.png'])
  await copyFile(name, 'dist/' + name)
await copyFile('../docs/home.png', 'dist/home.png')
for (const [face, out] of [
  ['dm-sans', 'body'],
  ['space-grotesk', 'display'],
]) {
  const root = 'node_modules/@fontsource-variable/' + face
  await copyFile(root + '/files/' + face + '-latin-wght-normal.woff2', 'dist/' + out + '.woff2')
  await copyFile(root + '/LICENSE', 'dist/' + face + '-license.txt')
}
await copyFile('node_modules/three/LICENSE', 'dist/three-license.txt')
await build({
  entryPoints: ['app.js'],
  outdir: 'dist',
  bundle: true,
  minify: true,
  splitting: true,
  format: 'esm',
  target: 'es2022',
})
