import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { DECLUTTER_MODES, type PanelAction, type PanelEvent, type SceneFrame, type SessionState } from '@dsh-uml-viewer/contracts'
import { mountMoreMenu, moreMenuEntries } from '../src/more-menu.js'
import { mountTopBar } from '../src/topbar.js'
import { PanelController, type PanelStream } from '../src/panel.js'
import { ENGLISH_TEXT, translate, type PanelText } from '../src/locale.js'
import { Element, makeDocument } from './dom.js'
import { fakeCanvas } from './fakes.js'

const frame = JSON.parse(readFileSync(new URL('../../../crates/frame/tests/fixtures/frames/root.frame.json', import.meta.url), 'utf8')) as SceneFrame
const existingPackage = frame.world.find(item => item.kind === 'package')!
const multiPackageFrame: SceneFrame = {
  ...frame,
  world: [
    ...frame.world,
    { ...existingPackage, id: ':extra' },
  ],
}

function deferred<T>() {
  let resolve!: (value: T) => void
  let reject!: (reason: unknown) => void
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no })
  return { promise, resolve, reject }
}

function stateWith(declutter: string | null): SessionState {
  return {
    schema: 'dsh-uml-viewer/session-state', version: 1, diagram: null, context: null,
    focus: [], proposalId: null, openLayer: null, declutter,
    camera: { x: 0, y: 0, zoom: 1 }, selected: null, detail: null,
  }
}

async function flush(): Promise<void> {
  await new Promise<void>(resolve => setImmediate(resolve))
}

function visibleText(element: Element): string {
  return element.descendants().map(child => child.textContent).join('')
}

const CHINESE_TEXT: PanelText = {
  language: 'zh',
  t: (key, params) => translate('zh', key, params),
  subscribe: () => () => {},
}

async function harness(options: { declutter?: string | null; rejectSave?: boolean; text?: PanelText; frame?: SceneFrame } = {}) {
  const ack = deferred<unknown>()
  let mounted = false
  const actions: { sessionId: string; action: PanelAction }[] = []
  const doc = makeDocument()
  const host = new Element('div', doc)
  const trigger = doc.createElement('button') as unknown as Element
  host.appendChild(trigger)
  const streams: { emit(event: PanelEvent): void }[] = []
  const controller = new PanelController({
    canvas: fakeCanvas(), paint() {},
    api: {
      watch() {
        const queue: PanelEvent[] = []
        let waiting: ReturnType<typeof deferred<IteratorResult<PanelEvent>>> | null = null
        let ended = false
        streams.push({ emit(event) {
          if (waiting) { waiting.resolve({ done: false, value: event }); waiting = null } else queue.push(event)
        } })
        return {
          [Symbol.asyncIterator]() {
            return { next: async () => {
              const value = queue.shift()
              if (value) return { done: false, value }
              if (ended) return { done: true, value: undefined }
              waiting = deferred<IteratorResult<PanelEvent>>()
              return waiting.promise
            } }
          },
          end() { ended = true; waiting?.resolve({ done: true, value: undefined }) },
        } satisfies PanelStream
      },
      action(sessionId, action) {
        actions.push({ sessionId, action })
        if (action.action === 'declutter') return ack.promise
        if (mounted && action.action === 'save' && options.rejectSave) return Promise.reject(new Error('save unavailable'))
        return Promise.resolve({ accepted: true, reason: null })
      },
    },
  })
  const emit = (event: PanelEvent): void => streams.at(-1)!.emit(event)
  await controller.open('session-a')
  emit({ kind: 'frame', seq: 1, frame: options.frame ?? frame })
  emit({ kind: 'state', state: stateWith(options.declutter ?? null), breadcrumbs: [{ id: null, name: 'Shop' }], status: null, proposals: [] })
  await flush()
  const text = options.text ?? ENGLISH_TEXT
  const menu = mountMoreMenu(host as unknown as HTMLElement, trigger as unknown as HTMLButtonElement, {
    text,
    entries: () => moreMenuEntries(controller, text),
  })
  const topHost = new Element('div', doc)
  const topBar = mountTopBar(topHost as unknown as HTMLElement, { controller, text })
  topBar.render(controller.current)
  const unsubscribe = controller.subscribe(() => topBar.render(controller.current))
  const declutterButton = topHost.descendants().find(child => child.className === 'dsh-uml-viewer-declutter')!
  actions.length = 0
  mounted = true
  const menuElement = host.children.find(child => child.className.includes('dsh-uml-viewer-more-menu'))!
  const item = (id: string): Element => menuElement.descendants().find(child =>
    child.tagName === 'button' && child.dataset.entry === id)!
  return {
    ack, actions, controller, menu, menuElement, trigger, item, emit, host, topBar, declutterButton,
    dispose() {
      unsubscribe()
      topBar.dispose()
      menu.dispose()
      void controller.close()
    },
  }
}

describe('the top bar More menu and declutter cycle button (#46)', () => {
  it('has role="menu" only while open, so the host does not read a hidden modal', async () => {
    const h = await harness()
    expect(h.menuElement.hasAttribute('role')).toBe(false)
    expect(h.menuElement.hidden).toBe(true)
    h.menu.open()
    expect(h.menuElement.getAttribute('role')).toBe('menu')
    expect(h.menuElement.hidden).toBe(false)
    expect(h.trigger.getAttribute('aria-expanded')).toBe('true')
    h.menu.close()
    expect(h.menuElement.hasAttribute('role')).toBe(false)
    expect(h.trigger.getAttribute('aria-expanded')).toBe('false')
    h.dispose()
  })

  it('keeps only non-declutter commands in More and exposes declutter cycling on the top bar button', async () => {
    const h = await harness()
    h.menu.open()
    const fit = h.item('fit')
    expect(visibleText(fit)).toContain('Fit view')
    expect(fit.getAttribute('aria-keyshortcuts')).toBe('Ctrl+0')
    expect(visibleText(fit)).toContain('Ctrl+0')
    expect(h.menuElement.descendants().filter(child => child.getAttribute('role') === 'menuitemradio')).toHaveLength(0)
    expect(h.menuElement.descendants().filter(child => child.getAttribute('role') === 'menuitemcheckbox')).toHaveLength(0)

    expect(h.declutterButton.textContent).toBe('Full')
    expect(h.declutterButton.dataset.mode).toBe('full')
    expect(h.declutterButton.disabled).toBe(false)
    h.dispose()
  })

  it('fits the view from the menu, like Ctrl+0', async () => {
    const h = await harness()
    h.controller.setViewport(800, 600)
    await flush()
    h.actions.length = 0
    h.menu.open()
    h.item('fit').fire('click')
    await flush()
    const camera = h.actions.find(entry => entry.action.action === 'camera')
    expect(camera).toBeTruthy()
    h.dispose()
  })

  it('cycles only effective modes in single-package views and fits the incoming decluttered frame', async () => {
    const h = await harness()
    h.controller.setViewport(800, 600)
    await flush()
    h.actions.length = 0

    h.declutterButton.fire('click', { shiftKey: false })
    expect(h.actions.at(-1)!.action).toEqual({ action: 'declutter', mode: 'triangles' })
    h.ack.resolve({ ok: true, value: { accepted: true, reason: null } })
    await flush()
    expect(h.declutterButton.dataset.mode).toBe('triangles')
    expect(h.declutterButton.textContent).toBe('Remove arrows')

    const zoomedIn: SceneFrame = { ...frame, camera: { x: 120, y: 80, zoom: 3 } }
    h.emit({ kind: 'frame', seq: 2, frame: zoomedIn })
    await flush()
    const fitted = h.actions.find(entry => entry.action.action === 'camera')
    expect(fitted).toBeTruthy()
    expect(h.controller.current.frame!.camera.zoom).toBeLessThanOrEqual(1)

    h.emit({ kind: 'state', state: stateWith(':elements'), breadcrumbs: [{ id: null, name: 'Shop' }], status: null, proposals: [] })
    await flush()
    expect(h.declutterButton.dataset.mode).toBe('elements')
    expect(h.declutterButton.textContent).toBe('Elements')

    const reverse = await harness({ declutter: ':full' })
    reverse.declutterButton.fire('click', { shiftKey: true })
    expect(reverse.actions.at(-1)!.action).toEqual({ action: 'declutter', mode: 'elements' })
    reverse.dispose()
    h.dispose()
  })

  it('cycles all five modes forward and backward when multiple packages are present', async () => {
    const h = await harness({ frame: multiPackageFrame })
    h.declutterButton.fire('click', { shiftKey: false })
    expect(h.actions.at(-1)!.action).toEqual({ action: 'declutter', mode: 'arrows' })
    h.ack.resolve({ ok: true, value: { accepted: true, reason: null } })
    await flush()
    expect(h.declutterButton.dataset.mode).toBe('arrows')
    expect(h.declutterButton.textContent).toBe('Arrows')

    const reverse = await harness({ frame: multiPackageFrame, declutter: ':full' })
    reverse.declutterButton.fire('click', { shiftKey: true })
    expect(reverse.actions.at(-1)!.action).toEqual({ action: 'declutter', mode: 'classes' })
    reverse.dispose()
    h.dispose()
  })

  it('saves exactly once after a declutter cycle is accepted, naming the target mode', async () => {
    const h = await harness({ declutter: ':arrows' })
    h.declutterButton.fire('click', { shiftKey: false })
    expect(h.actions.map(entry => entry.action.action)).toEqual(['declutter'])
    expect(h.actions[0]!.action).toEqual({ action: 'declutter', mode: 'triangles' })
    h.ack.resolve({ ok: true, value: { accepted: true, reason: null } })
    await flush()
    expect(h.actions).toEqual([
      { sessionId: 'session-a', action: { action: 'declutter', mode: 'triangles' } },
      { sessionId: 'session-a', action: { action: 'save' } },
    ])
    expect(h.declutterButton.textContent).toBe('Remove arrows')
    h.dispose()
  })

  it.each([
    { accepted: false, reason: 'refused' },
    { ok: false, error: { message: 'remote failure' } },
    null,
  ])('does not save after a non-success acknowledgement (%j)', async result => {
    const h = await harness()
    h.declutterButton.fire('click', { shiftKey: false })
    h.ack.resolve(result)
    await flush()
    expect(h.actions.map(entry => entry.action.action)).toEqual(['declutter'])
    expect(h.declutterButton.dataset.mode).toBe('full')
    h.dispose()
  })

  it('handles a rejected declutter promise without saving', async () => {
    const h = await harness()
    h.declutterButton.fire('click', { shiftKey: false })
    h.ack.reject(new Error('declutter unavailable'))
    await flush()
    expect(h.actions.map(entry => entry.action.action)).toEqual(['declutter'])
    expect(h.declutterButton.dataset.mode).toBe('full')
    h.dispose()
  })

  it('handles a rejected follow-up save without leaving the panel stuck', async () => {
    const h = await harness({ rejectSave: true })
    h.declutterButton.fire('click', { shiftKey: false })
    h.ack.resolve({ ok: true, value: { accepted: true, reason: null } })
    await flush()
    expect(h.actions.map(entry => entry.action.action)).toEqual(['declutter', 'save'])
    h.dispose()
  })

  it.each(DECLUTTER_MODES)('displays restored %s mode and wraps cleanly around the five modes in multi-package views', async mode => {
    const h = await harness({ declutter: `:${mode}`, frame: multiPackageFrame })
    expect(h.declutterButton.dataset.mode).toBe(mode)
    const next = DECLUTTER_MODES[(DECLUTTER_MODES.indexOf(mode) + 1) % DECLUTTER_MODES.length]!
    h.declutterButton.fire('click', { shiftKey: false })
    expect(h.actions.at(-1)!.action).toEqual({ action: 'declutter', mode: next })
    h.dispose()
  })

  it('localizes the top bar declutter button in Chinese', async () => {
    const h = await harness({ text: CHINESE_TEXT, declutter: ':triangles' })
    expect(h.declutterButton.textContent).toBe('移除箭头')
    expect(h.declutterButton.getAttribute('aria-label')).toContain('移除箭头')
    expect(h.declutterButton.getAttribute('aria-label')).toContain('元素')
    h.dispose()
  })

  it('rebuilds its items on every open, so no stale copy accumulates', async () => {
    const h = await harness()
    for (let i = 0; i < 3; i += 1) {
      h.menu.open()
      h.menu.close()
    }
    h.menu.open()
    const items = h.menuElement.descendants().filter(child => child.tagName === 'button')
    expect(items.map(item => item.dataset.entry)).toEqual(['fit'])
    h.dispose()
  })

  it('closes when its own button is pressed again, and on a press outside', async () => {
    const h = await harness()
    h.trigger.fire('click')
    expect(h.menu.isOpen()).toBe(true)
    h.trigger.fire('pointerdown')
    h.trigger.fire('click')
    expect(h.menu.isOpen()).toBe(false)
    h.menu.open()
    expect(h.menu.isOpen()).toBe(true)
    h.host.fire('pointerdown')
    expect(h.menu.isOpen()).toBe(false)
    h.menu.dispose()
    h.controller.close()
  })

  it('closes on Escape and returns the keyboard to its button', async () => {
    const h = await harness()
    h.menu.open()
    expect(h.menu.isOpen()).toBe(true)
    const event = h.menuElement.fire('keydown', { key: 'Escape' })
    expect(event.defaultPrevented).toBe(true)
    expect(h.menu.isOpen()).toBe(false)
    expect(h.menuElement.ownerDocument.activeElement).toBe(h.trigger)
    h.menu.dispose()
    h.controller.close()
  })

  it('removes its element and listeners on dispose', async () => {
    const h = await harness()
    h.menu.dispose()
    expect(h.menuElement.parent).toBeNull()
    expect(h.menu.isOpen()).toBe(false)
    h.controller.close()
  })
})
