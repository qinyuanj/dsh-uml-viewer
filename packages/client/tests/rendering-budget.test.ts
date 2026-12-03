import { afterEach, describe, expect, it, vi } from 'vitest'
vi.mock('react', () => ({ createElement: vi.fn(), useCallback: vi.fn(), useEffect: vi.fn(), useRef: vi.fn(), useState: vi.fn() }))
vi.mock('../src/font.js', () => ({ FONT_FAMILY: 'Sarasa', loadSarasa: () => Promise.resolve() }))
import type { PanelAck, PanelAction, PanelEvent, SceneFrame } from '@dsh-uml-viewer/contracts'
import { Measure, viewTransform, worldToScreen } from '../src/fit.js'
import { mountPanel, type ClientContext } from '../src/index.js'
import { paintAffinePreview, paintFrame, tierOf } from '../src/paint.js'
import { PanelController, type FitInsets } from '../src/panel.js'
import { makeDocument } from './dom.js'
import { fakeCanvas, installTokens, LIGHT_TOKENS, recordingContext } from './fakes.js'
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

const flushMicrotasks = async (): Promise<void> => {
  for (let i = 0; i < 8; i += 1) await Promise.resolve()
}

function attachOffscreenFactory(canvas: ReturnType<typeof fakeCanvas>): void {
  const doc = canvas.ownerDocument as unknown as { createElement?: (tag: string) => unknown }
  doc.createElement = () => {
    const offCtx = recordingContext()
    return {
      width: 0,
      height: 0,
      getContext: () => offCtx,
    }
  }
}

describe('rendering budget: A3 zero-stretch, B1 affine preview & batching, B3 coalescing, C1 overlay-aware fit', () => {
  afterEach(() => {
    vi.useRealTimers()
  })

  it('A3: sizes canvas backing store from live getBoundingClientRect and sets exact pixelWidth/rectWidth transform across DPR 1, 1.25, 1.5, 2', () => {
    const frame = golden('root')
    const dprs = [1, 1.25, 1.5, 2]
    for (const dpr of dprs) {
      const rw = 413.5
      const rh = 601.25
      const canvas = fakeCanvas({ tokens: LIGHT_TOKENS, dpr, width: rw, height: rh })
      paintFrame(frame, canvas)
      const expectedW = Math.max(1, Math.round(rw * dpr))
      const expectedH = Math.max(1, Math.round(rh * dpr))
      expect(canvas.width).toBe(expectedW)
      expect(canvas.height).toBe(expectedH)
      const transform = canvas.recording.ops.find(op => op.op === 'setTransform')
      expect(transform?.args).toEqual([expectedW / rw, 0, 0, expectedH / rh, 0, 0])
      const backingRatio = canvas.width / canvas.height
      const cssRatio = rw / rh
      expect(Math.abs(backingRatio / cssRatio - 1)).toBeLessThan(0.01)
    }
  })

  it('A3: sets object-fit: contain and repaints when matchMedia DPR listener fires', async () => {
    const doc = makeDocument()
    let dpr = 1
    const mediaListeners = new Set<() => void>()
    const view = doc.defaultView as Record<string, unknown>
    Object.defineProperty(view, 'devicePixelRatio', { get: () => dpr, configurable: true })
    view.matchMedia = () => ({
      addEventListener: (_type: string, fn: () => void) => { mediaListeners.add(fn) },
      removeEventListener: (_type: string, fn: () => void) => { mediaListeners.delete(fn) },
    })
    installTokens(LIGHT_TOKENS)
    const previousDocument = globalThis.document
    ;(globalThis as unknown as { document: unknown }).document = doc
    try {
      const stream = queue<PanelEvent>()
      const api = {
        watch: () => stream,
        action: async (): Promise<PanelAck> => ({ accepted: true, reason: null }),
      }
      const ctx: ClientContext = {
        slots: { register: () => () => {}, inject: () => {} },
        effect: () => {},
        inject: () => {},
        get: (name: string) => {
          if (name === 'remote') return { $mount: async () => {} }
          if (name === 'remote.umlViewer') return api
          return undefined
        },
      }
      const host = doc.createElement('div') as unknown as HTMLElement
      const dispose = await mountPanel(host, { sessionId: 's-dpr', ctx })
      const canvas = (host as unknown as { find(tag: string): HTMLElement & { width: number; height: number } }).find('canvas')
      expect(canvas.style.objectFit).toBe('contain')

      stream.push({ kind: 'ready', actions: ['viewport', 'camera'] })
      stream.push({ kind: 'frame', seq: 1, frame: golden('root') })
      await flushMicrotasks()
      expect(canvas.width).toBe(800)
      expect(canvas.height).toBe(600)

      dpr = 1.5
      for (const listener of [...mediaListeners]) listener()
      expect(canvas.width).toBe(1200)
      expect(canvas.height).toBe(900)

      dispose()
      expect(mediaListeners.size).toBe(0)
    } finally {
      ;(globalThis as unknown as { document: unknown }).document = previousDocument
    }
  })

  it('B1: batches multi-segment edges into one stroke per edge and evicts oldest Measure entries without clearing', () => {
    const base = golden('root')
    const multiPointEdge: SceneFrame['edges'][number] = {
      kind: 'stroke',
      lod: 'frames',
      from: ':a',
      to: ':b',
      hot: false,
      warm: false,
      dimmed: false,
      width: 2,
      stroke: { role: 'edge' },
      points: [[10, 10], [100, 10], [100, 120], [250, 120], [250, 220], [400, 220]],
    }
    const frame: SceneFrame = {
      ...base,
      camera: { x: 0, y: 0, zoom: 0.45 },
      world: [],
      edges: [multiPointEdge],
      chrome: [],
    }
    const canvas = fakeCanvas({ tokens: LIGHT_TOKENS, dpr: 1, width: 800, height: 600 })
    paintFrame(frame, canvas)
    const strokes = canvas.recording.ops.filter(op => op.op === 'stroke')
    expect(strokes).toHaveLength(1)

    let measureCalls = 0
    const ctx = recordingContext((text, size) => {
      measureCalls += 1
      return text.length * size * 0.5
    }) as unknown as CanvasRenderingContext2D
    const measure = new Measure(ctx)
    for (let i = 0; i < 4096; i += 1) {
      measure.measure(12, `label-${i}`)
    }
    expect(measureCalls).toBe(4096)
    // Exceeding capacity by 1 must evict only the oldest entry (label-0), NOT clear the other 4095.
    measure.measure(12, 'label-overflow')
    expect(measureCalls).toBe(4097)
    measure.measure(12, 'label-4095')
    expect(measureCalls).toBe(4097)
    measure.measure(12, 'label-0')
    expect(measureCalls).toBe(4098)
  })

  it('B1: uses affine snapshot preview during active gesture and performs exact vector repaint after 140ms idle or LOD crossing', async () => {
    vi.useFakeTimers()
    const stream = queue<PanelEvent>()
    const canvas = fakeCanvas({ tokens: LIGHT_TOKENS, dpr: 1, width: 800, height: 600 })
    attachOffscreenFactory(canvas)
    const ctrl = new PanelController({
      canvas,
      api: {
        watch: () => stream,
        action: async (): Promise<PanelAck> => ({ accepted: true, reason: null }),
      },
    })
    void ctrl.open('s-preview')
    await flushMicrotasks()

    const frame = golden('root')
    stream.push({ kind: 'ready', actions: ['viewport', 'camera'] })
    stream.push({ kind: 'frame', seq: 1, frame })
    await flushMicrotasks()

    // Direct preview check: same LOD blits cached bitmap via drawImage.
    canvas.recording.ops.length = 0
    const zoomed = { ...frame, camera: { ...frame.camera, x: frame.camera.x + 20 } }
    expect(paintAffinePreview(zoomed, canvas)).toBe(true)
    expect(canvas.recording.ops.some(op => op.op === 'drawImage')).toBe(true)
    expect(canvas.recording.ops.some(op => op.op === 'fillText')).toBe(false)

    // LOD tier crossing refuses preview so exact vector paint runs immediately.
    const lowLod: SceneFrame = { ...frame, camera: { ...frame.camera, zoom: 0.05 } }
    expect(tierOf(lowLod)).not.toBe(tierOf(frame))
    expect(paintAffinePreview(lowLod, canvas)).toBe(false)

    // Controller wheel gesture uses affine preview even when pointer is hovering a class, then repaints exact vector after 80ms idle.
    const hoveredClass = frame.world.find(item => item.kind === 'class')
    if (hoveredClass && hoveredClass.kind === 'class') {
      const view = viewTransform(frame, 800, 600)
      const [hx, hy] = worldToScreen(view, hoveredClass.rect.x + hoveredClass.rect.w / 2, hoveredClass.rect.y + hoveredClass.rect.h / 2)
      ctrl.hover(hx, hy)
    }
    canvas.recording.ops.length = 0
    ctrl.wheel(400, 300, 1, { control: true })
    expect(canvas.recording.ops.some(op => op.op === 'drawImage')).toBe(true)
    expect(canvas.recording.ops.some(op => op.op === 'fillText')).toBe(false)

    canvas.recording.ops.length = 0
    await vi.advanceTimersByTimeAsync(145)
    expect(canvas.recording.ops.some(op => op.op === 'fillText')).toBe(true)

    // Pointer drag uses affine preview during pointerMove and flushes to exact vector paint on pointerUp.
    ctrl.pointerDown(200, 200)
    canvas.recording.ops.length = 0
    ctrl.pointerMove(240, 220)
    expect(canvas.recording.ops.some(op => op.op === 'drawImage')).toBe(true)
    expect(canvas.recording.ops.some(op => op.op === 'fillText')).toBe(false)

    canvas.recording.ops.length = 0
    ctrl.pointerUp(240, 220)
    expect(canvas.recording.ops.some(op => op.op === 'fillText')).toBe(true)

    ctrl.detach()
  })

  it('B3: coalesces camera RPCs to at most 1 in-flight (latest-wins), guards stale frames, and skips save on frame arrival', async () => {
    const stream = queue<PanelEvent>()
    const sent: PanelAction[] = []
    let inFlightCamera = 0
    let maxInFlightCamera = 0
    const pendingResolvers: ((ack: PanelAck) => void)[] = []
    const canvas = fakeCanvas({ tokens: LIGHT_TOKENS, width: 800, height: 600 })
    const ctrl = new PanelController({
      canvas,
      api: {
        watch: () => stream,
        action: async (_s: string, a: PanelAction): Promise<PanelAck> => {
          sent.push(a)
          if (a.action === 'camera') {
            inFlightCamera += 1
            maxInFlightCamera = Math.max(maxInFlightCamera, inFlightCamera)
            return new Promise<PanelAck>(resolve => {
              pendingResolvers.push(ack => {
                inFlightCamera -= 1
                resolve(ack)
              })
            })
          }
          return { accepted: true, reason: null }
        },
      },
    })
    void ctrl.open('s-coalesce')
    await flushMicrotasks()

    const frame = golden('root')
    stream.push({ kind: 'ready', actions: ['viewport', 'camera', 'save'] })
    stream.push({ kind: 'frame', seq: 1, frame })
    await flushMicrotasks()
    sent.length = 0

    // Fire 20 rapid zoom gestures.
    for (let i = 0; i < 20; i += 1) {
      ctrl.wheel(400, 300, 1, { control: true })
    }
    const finalCamera = { ...ctrl.current.frame!.camera }
    expect(maxInFlightCamera).toBe(1)
    expect(sent.filter(a => a.action === 'camera')).toHaveLength(1)

    // Stale frame arrives mid-flight: must not overwrite local camera or send save.
    stream.push({ kind: 'frame', seq: 2, frame })
    await flushMicrotasks()
    expect(ctrl.current.frame!.camera).toEqual(finalCamera)
    expect(sent.filter(a => a.action === 'save')).toHaveLength(0)

    // Resolve first camera RPC -> latest queued camera dispatches immediately as RPC #2.
    pendingResolvers.shift()!({ accepted: true, reason: null })
    await flushMicrotasks()
    const cameraRpcs = sent.filter(a => a.action === 'camera')
    expect(cameraRpcs).toHaveLength(2)
    expect(cameraRpcs[1]).toEqual({ action: 'camera', ...finalCamera })
    expect(maxInFlightCamera).toBe(1)

    pendingResolvers.shift()!({ accepted: true, reason: null })
    await flushMicrotasks()
    ctrl.detach()
  })

  it('C1: fitCamera subtracts overlay insets + 16px CSS padding on all 4 sides and centers diagram with zero occlusion', async () => {
    const stream = queue<PanelEvent>()
    const insets: FitInsets = { top: 40, right: 0, bottom: 52, left: 0 }
    const canvas = fakeCanvas({ tokens: LIGHT_TOKENS, width: 600, height: 500 })
    const ctrl = new PanelController({
      canvas,
      fitInsets: () => insets,
      api: {
        watch: () => stream,
        action: async (): Promise<PanelAck> => ({ accepted: true, reason: null }),
      },
    })
    void ctrl.open('s-fit')
    await flushMicrotasks()

    const base = golden('root')
    const boxFrame: SceneFrame = {
      ...base,
      viewport: { width: 600, height: 500 },
      world: [{
        kind: 'class',
        lod: 'blocks',
        bounds: { x: 200, y: 100, w: 1000, h: 600 },
        dimmed: false,
        id: ':demo',
        owner: null,
        band: 'green',
        hovered: false,
        rect: { x: 200, y: 100, w: 1000, h: 600 },
        shape: 'rect',
        missing: false,
        fill: { role: 'quality-fill', grade: 9 },
        stroke: { role: 'quality-stroke', grade: 9 },
        strokeWidth: 2,
        grade: 9,
        selected: false,
        related: false,
      }],
      edges: [],
      chrome: [],
    }
    stream.push({ kind: 'ready', actions: ['viewport', 'camera'] })
    stream.push({ kind: 'frame', seq: 1, frame: boxFrame })
    await flushMicrotasks()

    ctrl.fit()
    const fitted = ctrl.current.frame!
    // availW = 600 - 32 = 568, availH = 500 - 40 - 52 - 32 = 376
    // fitZoom = min(568 / 1000, 376 / 600, 1.0) = 0.568
    expect(fitted.camera.zoom).toBeCloseTo(0.568, 6)

    const view = viewTransform(fitted, 600, 500)
    const [leftX, topY] = worldToScreen(view, 200, 100)
    const [rightX, bottomY] = worldToScreen(view, 1200, 700)
    // Strictly inside usable rect [16, 584] x [56, 432] with zero occlusion by top(40) or bottom(52) overlays.
    expect(leftX).toBeGreaterThanOrEqual(16 - 0.01)
    expect(rightX).toBeLessThanOrEqual(600 - 16 + 0.01)
    expect(topY).toBeGreaterThanOrEqual(insets.top + 16 - 0.01)
    expect(bottomY).toBeLessThanOrEqual(500 - insets.bottom - 16 + 0.01)
    // Centered inside the remaining usable rect!
    expect((leftX + rightX) / 2).toBeCloseTo(300, 4)
    expect((topY + bottomY) / 2).toBeCloseTo((insets.top + (500 - insets.bottom)) / 2, 4)

    ctrl.detach()
  })
})
