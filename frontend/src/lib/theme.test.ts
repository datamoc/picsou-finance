/// <reference types="node" />
import { readFileSync } from 'node:fs'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { applyPalette, applyTheme } from './theme'

// Read from disk: Vite rewrites new URL(…, import.meta.url) to a public/ file into a served path.
const themeInit = readFileSync(`${process.cwd()}/public/theme-init.js`, 'utf8')

function prefersDark(dark: boolean) {
  vi.stubGlobal('matchMedia', (query: string) => ({ matches: dark && query.includes('dark'), media: query }))
}

afterEach(() => {
  const html = document.documentElement
  html.classList.remove('dark')
  html.removeAttribute('data-theme')
  html.removeAttribute('data-palette')
  localStorage.clear()
  vi.unstubAllGlobals()
})

// Astryx's reset gives a root without data-theme `color-scheme: light dark`: under a dark OS the
// native controls of a light page would turn dark. Both writers must set it.
describe.each([
  ['applyTheme', (theme: string) => applyTheme(theme as 'light' | 'dark' | 'system')],
  ['public/theme-init.js', (theme: string) => {
    localStorage.setItem('theme', theme)
    new Function(themeInit)()
  }],
])('%s', (_name, apply) => {
  it.each([
    ['light', false, 'light'],
    ['dark', false, 'dark'],
    ['system', false, 'light'],
    ['system', true, 'dark'],
    ['light', true, 'light'],
  ])('%s with a dark OS %s sets data-theme to %s, matching the dark class', (theme, osDark, mode) => {
    prefersDark(osDark)
    apply(theme)
    const html = document.documentElement
    expect(html.dataset.theme).toBe(mode)
    expect(html.classList.contains('dark')).toBe(mode === 'dark')
  })
})

describe.each([
  ['applyPalette', (palette: string) => applyPalette(palette as 'green' | 'rainbow')],
  ['public/theme-init.js', (palette: string) => {
    prefersDark(false)
    localStorage.setItem('palette', palette)
    new Function(themeInit)()
  }],
])('chart colours: %s', (_name, apply) => {
  it.each(['green', 'rainbow'])('marks <html> with the %s palette', (palette) => {
    apply(palette)
    expect(document.documentElement.dataset.palette).toBe(palette)
  })
})

// A slice the rainbow forgot would stay green among the colours.
it('the rainbow palette redefines every slice colour', () => {
  const css = readFileSync(`${process.cwd()}/src/index.css`, 'utf8')
  const block = css.match(/:root\[data-palette='rainbow'\] \{([^}]*)\}/)?.[1] ?? ''
  for (let i = 1; i <= 10; i++) {
    expect(block).toContain(`--slice-${i}: oklch(`)
    expect(css).toContain(`[data-rank='${i}'] { --color-accent: var(--slice-${i}); }`)
  }
})
