import test from 'node:test'
import assert from 'node:assert/strict'
import { platform } from './downloads.mjs'

for (const [ua, expected, hints] of [
  ['Windows NT 10.0; Win64; x64', 'win'],
  ['Windows NT 10.0; Win64; x64', 'other', { arch: 'arm' }],
  ['Linux x86_64', 'linux'],
  ['Linux aarch64', 'other'],
  ['Linux i686', 'other'],
  ['Macintosh; Intel Mac OS X', 'mac'],
  ['Macintosh; Intel Mac OS X', 'apple', { arch: 'arm' }],
  ['Macintosh; Intel Mac OS X', 'intel', { arch: 'x86', bits: '64' }],
  ['Macintosh; Intel Mac OS X', 'other', { touch: 5 }],
  ['Linux x86_64; Android', 'other'],
  ['CrOS x86_64', 'other'],
  ['iPhone', 'other'],
  ['', 'other'],
])
  test(ua + ' → ' + expected, () => assert.equal(platform({ ua, ...hints }), expected))
