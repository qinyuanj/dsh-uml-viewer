import { afterEach, describe, expect, it, vi } from 'vitest'
vi.mock('react', () => ({ createElement: vi.fn(), useCallback: vi.fn(), useEffect: vi.fn(), useRef: vi.fn(), useState: vi.fn() }))
vi.mock('../src/font.js', () => ({ FONT_FAMILY: 'Sarasa', loadSarasa: () => Promise.resolve() }))
import type { PanelAck, PanelAction, PanelEvent } from '@dsh-uml-viewer/contracts'
import { mountPanel, type ClientContext } from '../src/index.js'
import { OverlayController } from '../src/overlays.js'
import { paintFrame } from '../src/paint.js'
import { PanelController } from '../src/panel.js'
import { makeDocument } from './dom.js'
import { fakeCanvas, installTokens, LIGHT_TOKENS } from './fakes.js'
import { golden } from './frames.js'

function queue<T>() {
  const items: T[] = []
  let wake: ((r: IteratorResult<T>) => void) | null = null
  let done = false
  return {
    push(item: T) {
      if (wake) {
        const w = wake
        wake = null
        w({ value: item, done: false })
      } else {
        items.push(item)
      }
    },
    end() {
      done = true
      if (wake) {
        const w = wake
        wake = null
        w({ value: undefined as never, done: true })
      }
    },
    async *[Symbol.asyncIterator]() {
      for (;;) {
        if (items.length) { yield items.shift()!; continue }
        if (done) return
        const next = await new Promise<IteratorResult<T>>(r => { wake = r })
        if (next.done) return
        yield next.value
      }
    },
  }
}

const settle = () => new Promise(resolve => setImmediate(resolve))
const flushMicrotasks = async (): Promise<void> => {
  for (let i = 0; i < 8; i += 1) await Promise.resolve()
}

describe('canvas stability', () => {
  afterEach(() => {
    vi.useRealTimers()
  })

  it('synchronously resizes backing store and repaints on setViewport without mutating camera.zoom, and preserves live viewport against stale frames', async () => {
    const stream = queue<PanelEvent>()
    const canvas = fakeCanvas({ tokens: LIGHT_TOKENS, dpr: 2, width: 800, height: 600 })
    const ctrl = new PanelController({
      canvas,
      api: {
        watch: () => stream,
        action: async (): Promise<PanelAck> => ({ accepted: true, reason: null }),
      },
    })
    void ctrl.open('session-sync')

    const frame = golden('root')
    const initialZoom = frame.camera.zoom
    stream.push({ kind: 'ready', actions: ['viewport'] })
    stream.push({ kind: 'frame', seq: 1, frame })
    await settle()

    const opsBefore = canvas.recording.ops.length
    ctrl.setViewport(480, 600)

    expect(canvas.width).toBe(960)
    expect(canvas.height).toBe(1200)
    expect(canvas.recording.ops.length).toBeGreaterThan(opsBefore)
    expect(ctrl.current.frame?.camera.zoom).toBe(initialZoom)
    expect(ctrl.current.frame?.viewport).toEqual({ width: 480, height: 600 })

    // A stale server frame carrying the old 800x600 viewport must not snap the canvas back.
    stream.push({ kind: 'frame', seq: 2, frame: { ...frame, viewport: { width: 800, height: 600 } } })
    await settle()
    expect(canvas.width).toBe(960)
    expect(canvas.height).toBe(1200)
    expect(ctrl.current.frame?.viewport).toEqual({ width: 480, height: 600 })

    // Direct paintFrame override also uses the live viewport instead of stale frame.viewport.
    const directCanvas = fakeCanvas({ tokens: LIGHT_TOKENS, dpr: 1.5 })
    paintFrame({ ...frame, viewport: { width: 800, height: 600 } }, directCanvas, undefined, { width: 500, height: 400 })
    expect(directCanvas.width).toBe(750)
    expect(directCanvas.height).toBe(600)

    ctrl.detach()
  })

  it('coalesces a rapid 10-step resize into <= 2 outbound viewport IPC calls while flushing initial mount immediately', async () => {
    vi.useFakeTimers()
    const stream = queue<PanelEvent>()
    const actions: PanelAction[] = []
    const canvas = fakeCanvas({ tokens: LIGHT_TOKENS, width: 800, height: 600 })
    const ctrl = new PanelController({
      canvas,
      api: {
        watch: () => stream,
        action: async (_s: string, a: PanelAction): Promise<PanelAck> => {
          actions.push(a)
          return { accepted: true, reason: null }
        },
      },
    })
    void ctrl.open('session-coalesce')
    await flushMicrotasks()

    const frame = golden('root')
    stream.push({ kind: 'ready', actions: ['viewport'] })
    await flushMicrotasks()

    // Initial mount viewport flushed immediately with zero delay.
    const initialViewports = actions.filter(a => a.action === 'viewport')
    expect(initialViewports).toEqual([{ action: 'viewport', viewport: { width: 800, height: 600 } }])

    stream.push({ kind: 'frame', seq: 1, frame })
    await flushMicrotasks()
    actions.length = 0

    // Simulate 10 rapid resize steps from dragging the docked drawer divider.
    for (let step = 1; step <= 10; step += 1) {
      ctrl.setViewport(800 - step * 20, 600)
    }

    // No IPC fired mid-drag before the settle timer elapses.
    expect(actions.filter(a => a.action === 'viewport')).toHaveLength(0)

    await vi.advanceTimersByTimeAsync(100)
    const sent = actions.filter(a => a.action === 'viewport')
    expect(sent.length).toBeLessThanOrEqual(2)
    expect(sent[sent.length - 1]).toEqual({ action: 'viewport', viewport: { width: 600, height: 600 } })

    ctrl.detach()
  })

  it('protects local optimistic camera from being clobbered by a stale frame during active pan/zoom', async () => {
    const stream = queue<PanelEvent>()
    const pendingCamera: { resolve: ((ack: PanelAck) => void) | null } = { resolve: null }
    const canvas = fakeCanvas({ tokens: LIGHT_TOKENS, width: 800, height: 600 })
    const ctrl = new PanelController({
      canvas,
      api: {
        watch: () => stream,
        action: async (_s: string, a: PanelAction): Promise<PanelAck> => {
          if (a.action === 'camera') {
            return new Promise<PanelAck>(resolve => { pendingCamera.resolve = resolve })
          }
          return { accepted: true, reason: null }
        },
      },
    })
    void ctrl.open('session-camera')
    await settle()

    const frame = golden('root')
    stream.push({ kind: 'ready', actions: ['viewport', 'camera'] })
    stream.push({ kind: 'frame', seq: 1, frame })
    await settle()

    // Start dragging to pan optimistically while camera IPC is in-flight.
    ctrl.pointerDown(100, 100)
    ctrl.pointerMove(180, 150)
    const optimistic = { ...ctrl.current.frame!.camera }
    expect(optimistic.x).not.toBe(frame.camera.x)

    // Stale server frame with old camera arrives mid-drag.
    stream.push({ kind: 'frame', seq: 2, frame: { ...frame, viewport: { width: 700, height: 600 } } })
    await settle()
    expect(ctrl.current.frame!.camera).toEqual(optimistic)

    // Even after pointerUp, camera IPC is still in-flight, so another stale frame must not clobber it.
    ctrl.pointerUp(180, 150)
    stream.push({ kind: 'frame', seq: 3, frame })
    await settle()
    expect(ctrl.current.frame!.camera).toEqual(optimistic)

    pendingCamera.resolve?.({ accepted: true, reason: null })
    await settle()
    ctrl.detach()
  })

  it('skips redundant save and card requests on viewport-only updates and while source drawer is open', async () => {
    vi.useFakeTimers()
    const doc = makeDocument()
    const resizeObserver: { trigger: (() => void) | null } = { trigger: null }
    class FakeResizeObserver {
      constructor(cb: () => void) { resizeObserver.trigger = cb }
      observe(): void {}
      disconnect(): void {}
    }
    ;(doc.defaultView as Record<string, unknown>).ResizeObserver = FakeResizeObserver
    ;(doc.defaultView as Record<string, unknown>).devicePixelRatio = 1
    installTokens(LIGHT_TOKENS)
    const previousDocument = globalThis.document
    ;(globalThis as unknown as { document: unknown }).document = doc

    try {
      const stream = queue<PanelEvent>()
      const actions: PanelAction[] = []
      let overlaysRef: OverlayController | null = null
      const remoteApi = {
        watch: () => stream,
        action: async (_s: string, a: PanelAction): Promise<PanelAck> => {
          actions.push(a)
          if (a.action === 'open-source') {
            return {
              accepted: true,
              reason: null,
              source: {
                file: 'src/core.ts',
                title: 'src/core.ts:1',
                line: 1,
                lang: 'typescript',
                rows: [
                  { number: 1, text: 'export class Core {}', display: 'export class Core {}', marked: true, tokens: [{ text: 'export class Core {}', kind: 'ink' }] },
                ],
              },
            }
          }
          return { accepted: true, reason: null }
        },
      }
      const ctx: ClientContext = {
        slots: { register: () => () => {}, inject: () => {} },
        effect: () => {},
        inject: () => {},
        get: (name: string) => {
          if (name === 'remote') return { $mount: async () => {} }
          if (name === 'remote.umlViewer') return remoteApi
          return undefined
        },
      }

      const host = doc.createElement('div') as unknown as HTMLElement
      const dispose = await mountPanel(host, {
        sessionId: 'session-no-storm',
        ctx,
        onOverlays: ctrl => { overlaysRef = ctrl },
      })

      const frame = golden('root')
      stream.push({ kind: 'ready', actions: ['viewport', 'card', 'save', 'open-source'] })
      stream.push({ kind: 'frame', seq: 1, frame })
      await flushMicrotasks()

      // Open the source drawer so overlays.current.drawer === 'source'.
      expect(overlaysRef).not.toBeNull()
      await overlaysRef!.openSource(':core')
      expect(overlaysRef!.current.drawer).toBe('source')
      actions.length = 0

      // Trigger resize observer and deliver viewport-only frame reply.
      const canvas = (host as unknown as { find(tag: string): HTMLElement }).find('canvas')
      canvas.getBoundingClientRect = () => ({ x: 0, y: 0, width: 520, height: 600, top: 0, left: 0, right: 520, bottom: 600 } as DOMRect)
      resizeObserver.trigger?.()
      await vi.advanceTimersByTimeAsync(100)
      stream.push({ kind: 'frame', seq: 2, frame: { ...frame, viewport: { width: 520, height: 600 } } })
      await flushMicrotasks()

      expect(actions.filter(a => a.action === 'viewport')).toHaveLength(1)
      expect(actions.filter(a => a.action === 'save')).toHaveLength(0)
      expect(actions.filter(a => a.action === 'card')).toHaveLength(0)

      // Even if a non-viewport state+frame arrives while source drawer is open, card refresh is still skipped.
      stream.push({
        kind: 'state',
        state: {
          schema: 'dsh-uml-viewer/session-state', version: 1, diagram: 'diagram.edn',
          context: { kind: 'real', edn: '{:context :real}' }, focus: [], proposalId: null,
          openLayer: null, declutter: ':full', camera: frame.camera, selected: ':core', detail: null,
        },
        breadcrumbs: [{ id: null, name: 'Shop' }],
        status: null,
        proposals: [],
      })
      stream.push({ kind: 'frame', seq: 3, frame })
      await flushMicrotasks()
      expect(actions.filter(a => a.action === 'card')).toHaveLength(0)

      dispose()
    } finally {
      ;(globalThis as unknown as { document: unknown }).document = previousDocument
    }
  })
})
