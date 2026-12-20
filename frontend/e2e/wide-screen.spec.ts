import { test, expect } from '@playwright/test'
import { setupLocale } from './helpers'

// A maximised window on a 4K screen at 150 %: the pages follow it instead of stopping at a
// laptop's width and leaving grey on both sides.
test.use({ viewport: { width: 2560, height: 1440 } })

test('the home page uses the width of a large screen', async ({ page }) => {
  await setupLocale(page)
  await page.goto('/')
  await page.waitForLoadState('networkidle')

  const heading = page.getByRole('main').getByRole('heading', { level: 1 })
  await expect(heading).toBeVisible()
  const column = await heading.evaluate((el) => {
    const frame = el.closest('main, [role="main"]')!
    let node = el as HTMLElement
    while (node.parentElement && node.parentElement !== frame && !node.classList.contains('mx-auto')) node = node.parentElement
    return { used: node.getBoundingClientRect().width, room: frame.getBoundingClientRect().width }
  })

  expect(column.used / column.room).toBeGreaterThan(0.8)
})
