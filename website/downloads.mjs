// User-Agent strings on Apple silicon can claim to be Intel. Ask when uncertain.
export function platform({ ua = '', os = '', arch = '', bits = '', mobile, touch = 0 }) {
  if (
    mobile ||
    /Android|iPad|iPhone|iPod|CrOS|Mobile/i.test(ua) ||
    /Android|iOS|Chrome OS/i.test(os) ||
    (touch > 1 && /Mac/.test(ua))
  )
    return 'other'
  if (/macOS/i.test(os) || /Macintosh/.test(ua)) {
    if (arch === 'arm') return 'apple'
    if (arch === 'x86' && bits !== '32') return 'intel'
    return 'mac'
  }
  if (bits === '32' || /arm|aarch|i[3-6]86/i.test(arch || ua)) return 'other'
  if (!(arch === 'x86' && bits === '64') && !/Win64|x64|x86_64|amd64/i.test(ua)) return 'other'
  if (os === 'Windows' || /Windows NT/.test(ua)) return 'win'
  if (os === 'Linux' || /Linux/.test(ua)) return 'linux'
  return 'other'
}
