export type Theme = 'light' | 'dark' | 'system'

export function getStoredTheme(): Theme {
  return (localStorage.getItem('theme') as Theme) ?? 'system'
}

export function applyTheme(theme: Theme) {
  const root = document.documentElement
  const dark = theme === 'dark' || (theme === 'system' && window.matchMedia('(prefers-color-scheme: dark)').matches)
  root.classList.toggle('dark', dark)
  // Astryx reads the mode from `data-theme` on <html>: its reset gives a root without one
  // `color-scheme: light dark`, which draws native controls dark on a light page under a dark
  // OS. The root Theme (app/providers.tsx) writes it too once React renders; public/theme-init.js
  // writes it before the first paint.
  root.dataset.theme = dark ? 'dark' : 'light'
  localStorage.setItem('theme', theme)
}

/** The colours of the charts that tell categories apart: the app's green ramp, or a rainbow. */
export type Palette = 'green' | 'rainbow'

export function getStoredPalette(): Palette {
  return localStorage.getItem('palette') === 'rainbow' ? 'rainbow' : 'green'
}

export function applyPalette(palette: Palette) {
  // index.css does the rest; public/theme-init.js writes the same before the first paint.
  document.documentElement.dataset.palette = palette
  localStorage.setItem('palette', palette)
}

export function initSystemThemeListener() {
  window.matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => {
    if (getStoredTheme() === 'system') applyTheme('system')
  })
}
