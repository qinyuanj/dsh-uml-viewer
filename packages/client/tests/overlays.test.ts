import { describe, expect, it, vi } from 'vitest'
vi.mock('react', () => ({ createElement: vi.fn(), useEffect: vi.fn(), useRef: vi.fn(), useState: vi.fn() }))
import type { CardModel, PanelAck, PanelAction, SourceModel } from '@dsh-uml-viewer/contracts'
import { OverlayController } from '../src/overlays.js'
import { roleStyle, sourceRowWindow } from '../src/overlay-view.js'
import { resolveTheme } from '../src/theme.js'
import { DARK_TOKENS, fakeCanvas, LIGHT_TOKENS } from './fakes.js'

const card: CardModel = {
  id: ':core.order', title: 'Order', contentHeight: 300, viewHeight: 120, scroll: 0, maxScroll: 180,
  items: [{
    kind: 'stats', y: 40, h: 18, text: '+ place()', color: { role: 'ink' }, titleFont: false, x: 16, clipRight: 200,
    cells: [{ id: 'crap', text: '4.0', left: 210, right: 260, center: false, color: { role: 'quality-stroke', grade: 10 }, tip: null }],
    bars: [{ id: 'kill', left: 270, right: 370, fraction: 0.5, color: { role: 'quality-stroke', grade: 1 } }],
    stripe: false, swatch: { role: 'quality-stroke', grade: 5.5 }, clickable: true, module: false, opName: 'place', rel: null,
  }],
}

const source: SourceModel = {
  file: 'D:/p/src/order.rs', title: 'src/order.rs:2', line: 2, lang: 'rust',
  rows: [
    { number: 1, text: '// order', display: '// order', marked: false, tokens: [{ text: '// order', kind: 'comment' }] },
    { number: 2, text: 'pub fn place()', display: 'pub fn place()', marked: true, tokens: [{ text: 'pub fn place()', kind: 'ink' }] },
  ],
}

describe('overlay controller, theme roles, and source window bounds', () => {
  it('opens card and source, tracks back/close/locate, and handles refusals cleanly', async () => {
    const actions: PanelAction[] = []
    let failNext: string | null = null
    let openCard: CardModel | null = null
    const send = vi.fn(async (action: PanelAction): Promise<PanelAck | null> => {
      actions.push(action)
      if (failNext) { const reason = failNext; failNext = null; return { accepted: false, reason } }
      if (action.action === 'open-card') openCard = card
      if (action.action === 'close-card') openCard = null
      if (action.action === 'card' || action.action === 'scroll-card') return { accepted: true, reason: null, card: openCard }
      if (action.action === 'open-source') return { accepted: true, reason: null, source }
      return { accepted: true, reason: null }
    })
    const ctrl = new OverlayController(send)

    await ctrl.openCard(':core.order')
    expect(ctrl.current.card).toEqual(card)
    await ctrl.scrollCard(20)
    expect(actions).toContainEqual(expect.objectContaining({ action: 'scroll-card', delta: 20 }))

    await ctrl.openSource(':core.order', 'place')
    expect(ctrl.current.source).toEqual(source)
    expect(ctrl.current.drawer).toBe('source')
    ctrl.backToCard()
    expect(ctrl.current.source).toBeNull()
    expect(ctrl.current.card).toEqual(card)
    await ctrl.closeDrawer()
    expect(ctrl.current.card).toBeNull()
    expect(ctrl.drawerOpen).toBe(false)

    await ctrl.locate(':core.repo')
    expect(actions).toContainEqual({ action: 'locate', id: ':core.repo' })

    failNext = 'Source not found'
    await ctrl.openSource(':core.order', 'missing')
    expect(ctrl.current.failure).toBe('Source not found')
    ctrl.dispose()
  })

  it('resolves overlay color roles through theme tokens and bounds source row rendering', () => {
    const light = resolveTheme(fakeCanvas({ tokens: LIGHT_TOKENS }))
    const dark = resolveTheme(fakeCanvas({ tokens: DARK_TOKENS, dark: true }))
    expect(roleStyle({ role: 'ink' }, light)).toBe(LIGHT_TOKENS['--dsw-alias-label-primary'])
    expect(roleStyle({ role: 'ink' }, dark)).toBe(DARK_TOKENS['--dsw-alias-label-primary'])
    expect(roleStyle({ role: 'quality-stroke', grade: 1 }, dark)).not.toBe(roleStyle({ role: 'quality-stroke', grade: 10 }, dark))

    const win = sourceRowWindow(2000, 1000, 400)
    expect(win.end - win.start).toBeLessThanOrEqual(240)
    expect(win.start).toBeGreaterThan(0)
  })
})
