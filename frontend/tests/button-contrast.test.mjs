import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { join } from 'node:path'
import * as sass from 'sass'

const app = fileURLToPath(new URL('../app/', import.meta.url))
const css = sass.compile(join(app, 'assets/theme.sass'), { style: 'compressed' }).css
const rules = [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map(([, selector, body]) => [
  selector,
  Object.fromEntries(body.split(';').filter(part => part.startsWith('--')).map(part => {
    const colon = part.indexOf(':')
    return [part.slice(0, colon), part.slice(colon + 1)]
  })),
])
const accents = ['green', 'purple', 'blue', 'amber', 'red', 'teal', 'pink', 'slate']

function argumentsOf(value) {
  let depth = 0, start = 0
  const result = []
  for (let i = 0; i < value.length; i++) {
    if (value[i] === '(') depth++
    if (value[i] === ')') depth--
    if (value[i] === ',' && depth === 0) {
      result.push(value.slice(start, i).trim())
      start = i + 1
    }
  }
  return [...result, value.slice(start).trim()]
}

// Resolve the hex colors and sRGB mixes used by the theme's text and button tokens.
function color(value, tokens, seen = new Set()) {
  assert.ok(value, 'Missing color token')
  value = value.trim()
  const variable = value.match(/^var\((--[\w-]+)\)$/)
  if (variable) {
    assert.ok(!seen.has(variable[1]), `Circular color token ${variable[1]}`)
    return color(tokens[variable[1]], tokens, new Set([...seen, variable[1]]))
  }
  if (value === 'white') return [1, 1, 1]
  if (value === 'black') return [0, 0, 0]
  const hex = value.match(/^#([\da-f]{3}|[\da-f]{6})$/i)
  if (hex) {
    const digits = hex[1].length === 3 ? [...hex[1]].map(c => c + c).join('') : hex[1]
    return [0, 2, 4].map(i => parseInt(digits.slice(i, i + 2), 16) / 255)
  }
  if (value.startsWith('color-mix(')) {
    const [space, first, second] = argumentsOf(value.slice(10, -1))
    assert.equal(space, 'in srgb')
    const a = first.match(/^(.*)\s+(\d+(?:\.\d+)?)%$/)
    const b = second.match(/^(.*)\s+(\d+(?:\.\d+)?)%$/)
    const weight = a ? Number(a[2]) / 100 : b ? 1 - Number(b[2]) / 100 : 0.5
    const left = color(a ? a[1] : first, tokens, seen)
    const right = color(b ? b[1] : second, tokens, seen)
    return left.map((channel, i) => channel * weight + right[i] * (1 - weight))
  }
  assert.fail(`Unsupported color: ${value}`)
}
function luminance(rgb) {
  const linear = rgb.map(c => c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4)
  return linear[0] * 0.2126 + linear[1] * 0.7152 + linear[2] * 0.0722
}
function contrast(a, b) {
  const x = luminance(a), y = luminance(b)
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05)
}

test('button and text tokens meet WCAG AA in every theme and accent', () => {
  const pairs = [
    ['accent', 'accent-contrast'], ['accent-strong', 'accent-contrast'],
    ['accent-bg', 'accent-ink'], ['accent-hover-bg', 'text'],
    ['info', 'info-contrast'], ['info-hover', 'info-contrast'], ['info-bg', 'info-ink'],
    ['success', 'success-contrast'], ['success-hover', 'success-contrast'], ['success-bg', 'success-ink'],
    ['warn', 'warn-contrast'], ['warn-bg', 'warn-ink'],
    ['danger', 'danger-contrast'], ['danger-bg', 'danger-ink'],
    ['note', 'note-contrast'], ['note-bg', 'note-ink'],
    ['bg', 'text-muted'], ['bg-elevated', 'text-muted'], ['bg-hover', 'text-muted'],
    ['bg-elevated', 'link'], ['bg-hover', 'link-hover'],
  ]
  for (const theme of ['dark', 'light']) {
    for (const accent of accents) {
      const selectors = new Set([
        `[data-theme=${theme}]`, `[data-accent=${accent}]`,
        `[data-theme=${theme}][data-accent=${accent}]`, '[data-accent]',
      ])
      const tokens = Object.assign({}, ...rules.filter(([selector]) => selectors.has(selector)).map(([, values]) => values))
      for (const [background, foreground] of pairs) {
        const ratio = contrast(color(tokens['--' + background], tokens), color(tokens['--' + foreground], tokens))
        assert.ok(ratio >= 4.5, `${theme}/${accent}: ${foreground} on ${background} has contrast ${ratio.toFixed(2)}`)
      }
    }
  }
})

test('solid button fills use their matching foreground', () => {
  function sources(dir) {
    return readdirSync(dir, { withFileTypes: true }).flatMap(entry => {
      const path = join(dir, entry.name)
      return entry.isDirectory() ? sources(path) : entry.name.endsWith('.vue') ? [path] : []
    })
  }
  for (const path of sources(app)) {
    const source = readFileSync(path, 'utf8')
    for (const style of source.matchAll(/<style[^>]*>([\s\S]*?)<\/style>/g)) {
      for (const [, selector, body] of style[1].matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
        if (!/(button|btn|action|link|notification)/i.test(selector)) continue
        const fill = body.match(/(?:^|;)\s*background(?:-color)?\s*:\s*var\(--(accent|info|success|warn|danger|note)(?:-strong|-hover)?\)\s*(?:;|$)/)
        const foreground = body.match(/(?:^|;)\s*color\s*:\s*([^;]+)\s*(?:;|$)/)
        if (!fill || !foreground) continue
        assert.equal(foreground[1].trim(), `var(--${fill[1]}-contrast)`, `${path}: ${selector.trim()}`)
      }
    }
  }
})
