// Rebuild the native icon formats from the website logo on macOS.
const { Resvg } = require('@resvg/resvg-js')
const { execFileSync } = require('node:child_process')
const fs = require('node:fs')
const path = require('node:path')
const os = require('node:os')

process.chdir(path.resolve(__dirname, '..'))
const svg = fs.readFileSync('website/mark.svg', 'utf8')
const render = (size, source = svg) => new Resvg(source, {
  fitTo: { mode: 'width', value: size },
}).render().asPng()

fs.mkdirSync('assets', { recursive: true })
for (const size of [32, 256]) fs.writeFileSync('assets/icon-' + size + '.png', render(size))

// ICO with a PNG entry for each of the common Windows shell resolutions.
const sizes = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]
const header = Buffer.alloc(6 + 16 * sizes.length)
header.writeUInt16LE(1, 2)
header.writeUInt16LE(sizes.length, 4)
let offset = header.length
const images = sizes.map((size, index) => {
  const bytes = render(size)
  const pos = 6 + 16 * index
  header[pos] = header[pos + 1] = size % 256
  header.writeUInt16LE(1, pos + 4)
  header.writeUInt16LE(32, pos + 6)
  header.writeUInt32LE(bytes.length, pos + 8)
  header.writeUInt32LE(offset, pos + 12)
  offset += bytes.length
  return bytes
})
fs.writeFileSync('assets/NodRelio.ico', Buffer.concat([header, ...images]))

// macOS icons have breathing room around the rounded square.
const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'nodrelio-icon-'))
try {
  const icons = path.join(temp, 'NodRelio.iconset')
  fs.mkdirSync(icons)
  const mac = svg.replace('viewBox="0 0 48 48"', 'viewBox="-5 -5 58 58"')
  for (const size of [16, 32, 128, 256, 512]) {
    for (const scale of [1, 2]) {
      const filename = 'icon_' + size + 'x' + size + (scale === 2 ? '@2x' : '') + '.png'
      fs.writeFileSync(path.join(icons, filename), render(size * scale, mac))
    }
  }
  execFileSync('iconutil', ['-c', 'icns', icons, '-o', 'assets/NodRelio.icns'])
} finally {
  fs.rmSync(temp, {recursive: true, force: true})
}
