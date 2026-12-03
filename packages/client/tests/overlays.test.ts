import { describe, expect, it, vi } from 'vitest'
vi.mock('react', () => ({
  createElement: vi.fn((type: unknown, props: Record<string, unknown> | null, ...children: unknown[]) => ({ type, props, children })),
  useEffect: vi.fn(),
  useRef: vi.fn((initial: unknown) => ({ current: initial })),
  useState: vi.fn((initial: unknown) => [initial, vi.fn()]),
}))
import type { CardModel, PanelAck, PanelAction, SourceModel } from '@dsh-uml-viewer/contracts'
import { OverlayController } from '../src/overlays.js'
import { OVERLAY_STYLE, roleStyle, sourceRowWindow, SourceView } from '../src/overlay-view.js'
import { SOURCE_LINE_SOFT_LIMIT } from '../src/source-tokens.js'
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
  text: '// order\npub fn place()',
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

  it('renders SourceView with soft line truncation, expand button, and theme-aware CSS rules', () => {
    interface VNode { type: unknown; props: Record<string, unknown> | null; children: unknown[] }
    const findAll = (node: unknown, pred: (n: VNode) => boolean, out: VNode[] = []): VNode[] => {
      if (!node || typeof node !== 'object') return out
      if (Array.isArray(node)) { for (const child of node) findAll(child, pred, out); return out }
      const vnode = node as VNode
      if (pred(vnode)) out.push(vnode)
      if (Array.isArray(vnode.children)) findAll(vnode.children, pred, out)
      return out
    }
    const ctrl = new OverlayController(async () => ({ accepted: true, reason: null }))
    const longLine = `const x = "${'a'.repeat(SOURCE_LINE_SOFT_LIMIT + 50)}"`
    const model: SourceModel = {
      file: 'D:/p/src/long.ts', title: 'src/long.ts:1', line: 1, lang: 'typescript',
      text: `${longLine}\nreturn x`,
    }
    const tree = SourceView({ model, controller: ctrl, back: true })
    const lines = findAll(tree, n => n.props?.className === 'dsh-uml-source-line')
    expect(lines).toHaveLength(2)
    expect(lines[0]?.props?.['data-marked']).toBe(true)
    expect(lines[1]?.props?.['data-marked']).toBe(false)
    const expandButtons = findAll(tree, n => n.props?.className === 'dsh-uml-source-expand')
    expect(expandButtons).toHaveLength(1)
    expect(expandButtons[0]?.children.join('')).toBe(`Expand full line (+${longLine.length - SOURCE_LINE_SOFT_LIMIT} chars)`)

    expect(OVERLAY_STYLE).toContain('background: transparent; border: 0; border-radius: 0;')
    expect(OVERLAY_STYLE).toContain('--dsw-alias-bg-module-platform, var(--dsw-alias-bg-layer-3)')
    expect(OVERLAY_STYLE).toContain('box-shadow: inset 3px 0 0 var(--dsw-alias-state-business-primary)')
    expect(OVERLAY_STYLE).toContain('.dsh-uml-source-line[data-marked=true] .dsh-uml-source-gutter')
    expect(OVERLAY_STYLE).toContain('var(--dsw-alias-state-warn-hover, #b45309)')
    expect(OVERLAY_STYLE).toContain('body[data-ds-dark-theme] .dsh-uml-source-line [data-token=string]')
    expect(OVERLAY_STYLE).toContain('[data-theme="dark"] .dsh-uml-source-line [data-token=string]')
    ctrl.dispose()
  })
})
