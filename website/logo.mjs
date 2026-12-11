// Run npm run logo to export the vector brand assets from the model.
import { writeFileSync } from 'node:fs'
import { mark } from './src/wings.js'
const n = (v) => +v.toFixed(5)
const group = mark
  .map(
    (k) =>
      '    <rect x="-0.425" y="' +
      n(-k.h / 2) +
      '" width="0.85" height="' +
      n(k.h) +
      '" rx="0.12" transform="translate(' +
      n(k.x) +
      ' ' +
      n(k.y) +
      ') rotate(' +
      n((k.angle * 180) / Math.PI) +
      ')"/>',
  )
  .join('\n')
for (const square of [true, false]) {
  const svg =
    '<svg xmlns="http://www.w3.org/2000/svg" width="320" height="' +
    (square ? 320 : 160) +
    '" viewBox="-8 ' +
    (square ? '-8 16 16' : '-4 16 8') +
    '">\n  <title>ALI — Corne wings</title>\n' +
    (square ? '  <rect x="-8" y="-8" width="16" height="16" rx="3" fill="#1a1b26"/>\n' : '') +
    '  <g fill="#bb9af7">\n' +
    group +
    '\n  </g>\n</svg>\n'
  writeFileSync('public/' + (square ? 'ali' : 'wings') + '.svg', svg)
}
