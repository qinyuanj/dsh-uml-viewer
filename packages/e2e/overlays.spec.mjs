import { test, expect } from '@playwright/test'
import { launchViewerLane } from './lane.mjs'
import { holdRenderer, producerFrame, screenRect, settleCanvas, toScreen } from './canvas.mjs'
import { TARGET_LINE, TARGET_TEXT } from './inspector-project.mjs'
import { chooseContext, switcherButton } from './switcher.mjs'
import { toggleFullscreen } from './lifecycle.mjs'

let lane

test.beforeAll(async ({ browser }) => { lane = await launchViewerLane(browser) })
test.afterAll(async () => { await lane?.close() })

const card = panel => panel.panel.getByRole('dialog', { name: 'Class card Catalog', exact: true })
const sources = panel => panel.panel.locator('.dsh-uml-source[role="dialog"]')
const drawers = panel => panel.panel.locator('.dsh-uml-drawer')
const layout = panel => panel.panel.getAttribute('data-layout')

async function openCatalog(panel) {
  const frame = await producerFrame(panel, { root: lane.projects.inspector, home: lane.home })
  const item = frame.world.find(item => item.kind === 'class' && item.id === ':catalog')
  expect(item, 'real producer frame contains the catalog module').toBeTruthy()
  const rect = screenRect(frame, item.rect)
  await panel.canvas.dblclick({ position: { x: rect.x + 12, y: rect.y + 12 } })
  await expect(card(panel)).toBeVisible()
  return card(panel)
}

async function metrics(scroll) {
  return scroll.evaluate(element => ({
    top: element.scrollTop, left: element.scrollLeft,
    max: element.scrollHeight - element.clientHeight,
    horizontal: element.scrollWidth - element.clientWidth,
    width: element.clientWidth,
  }))
}

async function clickRow(row) {
  await row.scrollIntoViewIfNeeded()
  const visible = await row.evaluate(element => {
    const row = element.getBoundingClientRect()
    const viewport = element.closest('.dsh-uml-card-scroll').getBoundingClientRect()
    return { x: Math.min(row.right, viewport.right) - row.left - 12, y: row.height / 2 }
  })
  await row.click({ position: visible })
}

async function narrowSidebar(panel, width = 400) {
  const current = await panel.panel.evaluate(element => element.clientWidth)
  if (current <= width + 40) return current
  const box = await panel.panel.boundingBox()
  const handle = panel.page.locator('[data-sidebar-right-resize], [role="separator"][aria-orientation="vertical"]').last()
  if (await handle.count()) {
    const grip = await handle.boundingBox()
    const x = grip.x + grip.width / 2
    const y = grip.y + grip.height / 2
    await panel.page.mouse.move(x, y)
    await panel.page.mouse.down()
    await panel.page.mouse.move(x + (current - width), y, { steps: 10 })
    await panel.page.mouse.up()
  } else {
    const viewport = panel.page.viewportSize()
    await panel.page.setViewportSize({ width: Math.max(800, Math.round(viewport.width - (box.width - width) * 2)), height: viewport.height })
  }
  // The sidebar drag and the page resize both shrink the canvas box under the
  // panel; the panel paints the new box one resident round trip later, and a
  // pointer aimed from the producer oracle before that repaint resolves to a
  // different world point and opens no class card (#148). Hold the renderer so
  // the repaint cannot have happened yet, then wait for it like a user would.
  await holdRenderer(panel)
  await settleCanvas(panel)
  return panel.panel.evaluate(element => element.clientWidth)
}

async function cardNotch(panel, scroll, direction) {
  const before = await metrics(scroll)
  const expected = Math.max(0, Math.min(before.max, before.top + direction * 48))
  const box = await scroll.boundingBox()
  await panel.page.mouse.move(box.x + box.width / 2, box.y + box.height / 2)
  await panel.page.mouse.wheel(0, direction * 100)
  await expect.poll(async () => (await metrics(scroll)).top).toBe(expected)
}

test('no inspector: the switcher changes the discussion, P returns to the source tree root (#47)', async () => {
  const panel = await lane.openPanel('inspector')
  await expect(panel.panel.getByRole('complementary')).toHaveCount(0)
  await expect(panel.panel.getByText('检查器')).toHaveCount(0)
  await expect(panel.panel.locator('[data-summary-kind]')).toHaveCount(0)
  await expect(switcherButton(panel)).toHaveText(/Source diagram/)
  await openCatalog(panel)
  await card(panel).getByRole('button', { name: 'Close class card' }).click()
  await expect(card(panel)).toHaveCount(0)

  await chooseContext(panel, 'Inspector proposal')
  await expect(panel.summary).toHaveAttribute('data-view', 'proposal')
  await expect(panel.summary).toHaveAttribute('data-context', 'proposal')
  await expect(panel.summary).toContainText('Inspector proposal')
  await expect(switcherButton(panel)).toHaveText(/Inspector proposal/)
  await panel.page.keyboard.press('p')
  await expect(panel.summary).toHaveAttribute('data-view', 'source')
  await expect(panel.summary).toHaveAttribute('data-context', 'real')
  await expect(panel.summary).toHaveAttribute('data-depth', 'root')
  await expect(switcherButton(panel)).toHaveText(/Source diagram/)
  await openCatalog(panel)
  await expect(panel.panel.locator('.dsh-uml-overlay-failure')).toHaveCount(0)
  expect(panel.problems).toEqual([])
})

test('in a narrow sidebar the class card is a bottom drawer over the lower half; wheel steps clamp and it scrolls sideways', async () => {
  const panel = await lane.openPanel('inspector')
  const width = await narrowSidebar(panel)
  expect(width, 'the sidebar is about 400px wide').toBeLessThan(520)
  await expect(panel.panel).toHaveAttribute('data-layout', 'drawer')
  const dialog = await openCatalog(panel)
  await expect(drawers(panel)).toHaveCount(1)
  const area = await panel.panel.locator('.dsh-uml-viewer-canvas-area').boundingBox()
  const drawer = await dialog.boundingBox()
  expect(Math.abs(drawer.y + drawer.height - (area.y + area.height))).toBeLessThanOrEqual(2)
  expect(Math.abs(drawer.height - area.height / 2)).toBeLessThanOrEqual(2)
  expect(Math.abs(drawer.width - area.width)).toBeLessThanOrEqual(2)
  const canvas = await panel.canvas.boundingBox()
  expect(drawer.y - canvas.y, 'the upper half of the diagram stays visible').toBeGreaterThan(canvas.height * 0.4)
  await lane.screenshot(panel, 't49-drawer-narrow')

  const scroll = dialog.locator('.dsh-uml-card-scroll')
  const cameraBefore = await panel.summary.innerText()
  expect((await metrics(scroll)).horizontal, 'the 560px column plan scrolls sideways in a narrow drawer').toBeGreaterThan(50)
  expect((await metrics(scroll)).max).toBeGreaterThan(192)
  for (let n = 0; n < 4; n += 1) await cardNotch(panel, scroll, 1)
  expect((await metrics(scroll)).top).toBe(192)
  const maximum = (await metrics(scroll)).max
  for (let n = 0; n < Math.ceil(maximum / 48) + 2; n += 1) await cardNotch(panel, scroll, 1)
  expect((await metrics(scroll)).top).toBe(maximum)
  for (let n = 0; n < Math.ceil(maximum / 48) + 2; n += 1) await cardNotch(panel, scroll, -1)
  expect((await metrics(scroll)).top).toBe(0)
  await scroll.focus()
  await panel.page.keyboard.press('End')
  await expect.poll(async () => (await metrics(scroll)).top).toBe(maximum)
  await cardNotch(panel, scroll, -1)
  expect((await metrics(scroll)).top).toBe(maximum - 48)
  await panel.page.keyboard.press('Home')
  await expect.poll(async () => (await metrics(scroll)).top).toBe(0)
  await cardNotch(panel, scroll, 1)
  expect((await metrics(scroll)).top).toBe(48)
  expect(await panel.summary.innerText(), 'card wheel does not zoom the diagram').toBe(cameraBefore)
  await dialog.getByRole('button', { name: 'Close class card' }).click()
  await expect(drawers(panel)).toHaveCount(0)
  expect(panel.problems).toEqual([])
})

test('a member source replaces the card in the same drawer at its line; back returns to the card', async () => {
  const panel = await lane.openPanel('inspector')
  await panel.page.context().grantPermissions(['clipboard-read', 'clipboard-write'])
  const dialog = await openCatalog(panel)
  await dialog.locator('[data-card-module]').click()
  await expect(sources(panel)).toHaveCount(1)
  await expect(card(panel)).toHaveCount(0)
  await expect(drawers(panel)).toHaveCount(1)
  const source = sources(panel).first()
  await expect(source).toHaveAttribute('aria-label', /Source window .*catalog\.ts$/)
  await expect(source.locator('.dsh-uml-source-scroll')).toHaveAttribute('data-source-rows', '84')
  await expect(source.locator('[data-source-line="1"]')).toBeInViewport()
  expect(await source.locator('[data-source-line]').count()).toBeLessThanOrEqual(84)
  await expect(source.locator('[data-marked=true]')).toHaveCount(0)
  expect((await metrics(source.locator('.dsh-uml-source-scroll'))).top).toBe(0)

  await source.getByRole('button', { name: 'Back to class card' }).click()
  await expect(card(panel)).toBeVisible()
  await expect(sources(panel)).toHaveCount(0)
  await expect(drawers(panel)).toHaveCount(1)

  await clickRow(card(panel).locator('[data-member="target"]'))
  await expect(sources(panel)).toHaveCount(1)
  await expect(card(panel)).toHaveCount(0)
  await expect(drawers(panel)).toHaveCount(1)
  await expect(source).toHaveAttribute('aria-label', /catalog\.ts:82$/)
  const target = source.locator(`[data-source-line="${TARGET_LINE}"][data-marked=true]`)
  await expect(source.locator('[data-marked=true]')).toHaveCount(1)
  await expect(target.locator('code')).toHaveText(TARGET_TEXT)
  await expect(target).toBeInViewport()
  await expect.poll(async () => (await metrics(source.locator('.dsh-uml-source-scroll'))).top).toBeGreaterThan(0)
  expect(await target.evaluate(row => {
    const viewport = row.closest('.dsh-uml-source-scroll').getBoundingClientRect()
    const rect = row.getBoundingClientRect()
    return rect.top >= viewport.top && rect.bottom <= viewport.bottom
  }), 'line 82 is inside its scrolled source viewport').toBe(true)
  await expect(target.locator('.dsh-uml-source-gutter')).toHaveCSS('user-select', 'none')
  await lane.screenshot(panel, 't49-drawer-source')
  const keyword = await target.locator('code').getByText('function', { exact: true }).boundingBox()
  expect(keyword).toBeTruthy()
  // A real drag selects the word's exact glyph range. Native Windows word
  await panel.page.mouse.move(keyword.x + 0.1, keyword.y + keyword.height / 2)
  await panel.page.mouse.down()
  await panel.page.mouse.move(keyword.x + keyword.width - 0.1, keyword.y + keyword.height / 2, { steps: 8 })
  await panel.page.mouse.up()
  expect(await panel.page.evaluate(() => getSelection().toString())).toBe('function')
  await panel.page.keyboard.press('Control+c')
  await expect.poll(() => panel.page.evaluate(() => navigator.clipboard.readText())).toBe('function')

  await source.getByRole('button', { name: 'Back to class card' }).click()
  await expect(card(panel)).toBeVisible()
  await clickRow(card(panel).locator('[data-rel=":companion"]').first())
  const otherCard = panel.panel.getByRole('dialog', { name: 'Class card Companion', exact: true })
  await expect(otherCard).toBeVisible()
  await expect(drawers(panel)).toHaveCount(1)
  await clickRow(otherCard.locator('[data-card-module]'))
  await expect(sources(panel).first()).toHaveAttribute('aria-label', /companion\.ts$/)
  await expect(drawers(panel)).toHaveCount(1)
  await sources(panel).first().getByRole('button', { name: 'Close source window' }).click()
  await expect(drawers(panel)).toHaveCount(0)
  expect(panel.problems).toEqual([])
})

test('Esc closes the drawer first, from the source or the canvas, and only then goes back a level', async () => {
  const deep = await lane.openPanel('deep')
  const root = await producerFrame(deep, { root: lane.projects.deep, home: lane.home })
  const core = root.world.find(item => item.id === ':core' && (item.kind === 'class' || item.kind === 'package'))
  await lane.point(deep, toScreen(root, core.rect.x + core.rect.w / 2, core.rect.y + core.rect.h / 2), 2)
  await expect(deep.summary).toHaveAttribute('data-depth', 'drilled', { timeout: 30_000 })
  const drilled = await producerFrame(deep, { root: lane.projects.deep, home: lane.home, focus: ':core' })
  const order = drilled.world.find(item => item.kind === 'class' && item.id === ':core.order')
  const at = toScreen(drilled, order.rect.x + 12, order.rect.y + 12)
  const orderCard = deep.panel.getByRole('dialog', { name: /^Class card / })

  await lane.point(deep, at, 2)
  await expect(orderCard).toBeVisible()
  await deep.canvas.focus()
  await deep.page.keyboard.press('Escape')
  await expect(drawers(deep)).toHaveCount(0)
  await expect(deep.summary).toHaveAttribute('data-depth', 'drilled')

  await lane.point(deep, at, 2)
  await expect(orderCard).toBeVisible()
  await clickRow(orderCard.locator('[data-card-module]'))
  await expect(sources(deep)).toHaveCount(1)
  await expect(sources(deep).locator('.dsh-uml-source-scroll')).toBeFocused()
  await deep.page.keyboard.press('Escape')
  await expect(drawers(deep)).toHaveCount(0)
  await expect(deep.summary).toHaveAttribute('data-depth', 'drilled')
  await expect(deep.canvas).toBeFocused()
  await deep.page.keyboard.press('Escape')
  await expect(deep.summary).toHaveAttribute('data-depth', 'root')
  expect(deep.problems).toEqual([])
})

test('from 900px of panel width the class card docks on the right beside the diagram, and below it returns to the drawer', async () => {
  const panel = await lane.openPanel('inspector')
  await narrowSidebar(panel)
  await expect(panel.panel).toHaveAttribute('data-layout', 'drawer')
  const dialog = await openCatalog(panel)
  await toggleFullscreen(panel, true)
  await expect.poll(() => panel.panel.evaluate(element => element.clientWidth)).toBeGreaterThanOrEqual(900)
  await panel.page.setViewportSize({ width: 960, height: 1000 })
  await expect.poll(() => panel.panel.evaluate(element => element.clientWidth)).toBeGreaterThanOrEqual(900)
  expect(await panel.panel.evaluate(element => element.clientWidth), 'the panel is about 960px wide').toBeLessThanOrEqual(1000)
  await expect(panel.panel).toHaveAttribute('data-layout', 'docked')
  await expect(dialog).toBeVisible()
  await expect(drawers(panel)).toHaveCount(1)
  await expect.poll(async () => {
    const box = await dialog.boundingBox()
    const canvas = await panel.panel.locator('.dsh-uml-viewer-canvas-area').boundingBox()
    const backingWidth = await panel.canvas.evaluate(element => element.width / (window.devicePixelRatio || 1))
    return Math.round(box.x - (canvas.x + canvas.width)) === 0
      && Math.round(box.y - canvas.y) === 0
      && Math.round(box.height - canvas.height) === 0
      && Math.abs(backingWidth - canvas.width) <= 2
  }, { message: 'the docked card is reserved space and the diagram is refitted beside it' }).toBe(true)
  const area = await panel.panel.locator('.dsh-uml-viewer-canvas-area').boundingBox()
  const docked = await dialog.boundingBox()
  expect(area.x + area.width, 'no class or edge is under the card').toBeLessThanOrEqual(docked.x + 1)
  expect(area.width, 'the diagram keeps the larger share beside the card').toBeGreaterThan(docked.width)
  expect(docked.width, 'the docked column keeps a readable minimum').toBeGreaterThanOrEqual(419)
  await lane.screenshot(panel, 't49-docked-960')

  await toggleFullscreen(panel, false)
  await expect(panel.panel).toHaveAttribute('data-layout', 'drawer')
  await expect.poll(async () => {
    const box = await dialog.boundingBox()
    const canvas = await panel.panel.locator('.dsh-uml-viewer-canvas-area').boundingBox()
    return Math.round(box.width - canvas.width)
  }).toBe(0)
  await dialog.getByRole('button', { name: 'Close class card' }).click()
  await expect(drawers(panel)).toHaveCount(0)
  expect(panel.problems).toEqual([])
})

async function tokenColor(locator, property, token) {
  return locator.evaluate((element, { property, token }) => {
    const probe = document.createElement('span')
    probe.style.color = `var(${token})`
    element.append(probe)
    const expected = getComputedStyle(probe).color
    const actual = getComputedStyle(element)[property]
    const defined = getComputedStyle(element).getPropertyValue(token).trim()
    probe.remove()
    return { expected, actual, defined }
  }, { property, token })
}

test('card and source chrome follow host light and dark theme tokens', async () => {
  const panel = await lane.openPanel('inspector')
  const dialog = await openCatalog(panel)
  const cardColors = []
  for (const dark of [false, true]) {
    await panel.page.evaluate(dark => {
      if (dark) document.body.setAttribute('data-ds-dark-theme', '')
      else document.body.removeAttribute('data-ds-dark-theme')
    }, dark)
    for (const [property, token] of [['backgroundColor', '--dsw-alias-bg-layer-2'], ['color', '--dsw-alias-label-primary'], ['borderTopColor', '--dsw-alias-border-l2']]) {
      await expect.poll(async () => {
        const value = await tokenColor(dialog, property, token)
        return value.defined !== '' && value.actual === value.expected
      }, { message: `${dark ? 'dark' : 'light'} card ${property} resolves ${token}` }).toBe(true)
      cardColors.push((await tokenColor(dialog, property, token)).actual)
    }
  }
  expect(cardColors.slice(0, 3), 'host theme changes the card surface').not.toEqual(cardColors.slice(3))
  await clickRow(dialog.locator('[data-member="target"]'))
  const source = sources(panel).first()
  await expect(source).toBeVisible()
  await expect(source.locator(`[data-source-line="${TARGET_LINE}"][data-marked=true]`)).toBeInViewport()
  const styles = []
  for (const dark of [false, true]) {
    await panel.page.evaluate(dark => {
      if (dark) document.body.setAttribute('data-ds-dark-theme', '')
      else document.body.removeAttribute('data-ds-dark-theme')
    }, dark)
    const surfaces = [
      [source, 'backgroundColor', '--dsw-alias-bg-layer-2'],
      [source.locator('.dsh-uml-source-line[data-marked="false"] .dsh-uml-source-gutter').first(), 'backgroundColor', '--dsw-alias-bg-module-platform'],
      [source.locator('.dsh-uml-source-gutter').first(), 'color', '--dsw-alias-label-tertiary'],
      [source.locator('[data-token=keyword]').first(), 'color', '--dsw-alias-state-business-primary'],
      [source.locator('[data-token=comment]').first(), 'color', '--dsw-alias-label-tertiary'],
      [source, 'borderTopColor', '--dsw-alias-border-l2'],
    ]
    if (dark) {
      surfaces.push([source.locator('[data-token=string]').first(), 'color', '--dsw-alias-state-warn-primary'])
    }
    const colors = []
    for (const [element, property, token] of surfaces) {
      await expect.poll(async () => {
        const value = await tokenColor(element, property, token)
        return value.defined !== '' && value.actual === value.expected
      }, { message: `${dark ? 'dark' : 'light'} ${property} resolves ${token}` }).toBe(true)
      colors.push((await tokenColor(element, property, token)).actual)
    }
    const bgAudit = await source.evaluate(root => {
      const normalLine = root.querySelector('.dsh-uml-source-line[data-marked="false"]')
      const normalCode = normalLine?.querySelector('code')
      const normalToken = normalLine?.querySelector('[data-token]')
      const markedLine = root.querySelector('.dsh-uml-source-line[data-marked="true"]')
      const markedGutter = markedLine?.querySelector('.dsh-uml-source-gutter')
      const stringToken = root.querySelector('[data-token="string"]')
      return {
        normalLineBg: normalLine ? getComputedStyle(normalLine).backgroundColor : null,
        normalCodeBg: normalCode ? getComputedStyle(normalCode).backgroundColor : null,
        normalTokenBg: normalToken ? getComputedStyle(normalToken).backgroundColor : null,
        markedBg: markedLine ? getComputedStyle(markedLine).backgroundColor : null,
        markedShadow: markedLine ? getComputedStyle(markedLine).boxShadow : null,
        markedGutterBg: markedGutter ? getComputedStyle(markedGutter).backgroundColor : null,
        stringColor: stringToken ? getComputedStyle(stringToken).color : null,
      }
    })
    expect(bgAudit.normalLineBg, `${dark ? 'dark' : 'light'} normal line is transparent`).toBe('rgba(0, 0, 0, 0)')
    expect(bgAudit.normalCodeBg, `${dark ? 'dark' : 'light'} normal code is transparent`).toBe('rgba(0, 0, 0, 0)')
    expect(bgAudit.normalTokenBg, `${dark ? 'dark' : 'light'} normal token is transparent`).toBe('rgba(0, 0, 0, 0)')
    expect(bgAudit.markedBg, `${dark ? 'dark' : 'light'} marked line keeps subtle tint`).not.toBe('rgba(0, 0, 0, 0)')
    expect(bgAudit.markedShadow, `${dark ? 'dark' : 'light'} marked line shows 3px accent indicator`).toContain('3px')
    if (!dark) {
      expect(bgAudit.markedGutterBg, 'light marked gutter is tinted rather than flat white').not.toBe('rgb(255, 255, 255)')
      expect(bgAudit.stringColor, 'light string token uses high-contrast amber').toBe('rgb(180, 83, 9)')
    }
    styles.push(colors)
  }
  expect(styles[0].slice(0, 6), 'host theme changes overlay surfaces and text').not.toEqual(styles[1].slice(0, 6))
  expect(styles[0][0], 'source background switches with host theme').not.toBe(styles[1][0])
  expect(panel.problems).toEqual([])
})
