import { DECLUTTER_MODES, type BreadcrumbLevel, type DeclutterMode, type DiscussionContext, type PanelAck,
  type PanelAction, type PanelEvent, type PanelOwner, type ProposalEntry, type RequestStatusEntry,
  type SceneFrame, type SearchResult, type SessionStatus } from '@dsh-uml-viewer/contracts'
import { hitTest, invalidateBitmapCache, paintAffinePreview, paintFrame } from './paint.js'
import { hoverAt, sameHover, showsPopup, withHover, type HoverHit } from './hover.js'
import { cssToWorld } from './fit.js'
import { resolveTheme } from './theme.js'

export interface PanelStream extends AsyncIterable<PanelEvent> {
  dispose?(): void
  end?(): void
}

export interface PanelRemoteApi {
  watch(sessionId: string): PanelStream
  watchOwned?(sessionId: string, owner: PanelOwner, language: string): PanelStream
  closeOwned?(sessionId: string, owner: PanelOwner): Promise<unknown>
  action(sessionId: string, action: PanelAction): Promise<unknown>
  close?(sessionId: string): Promise<unknown>
}

export interface SearchState {
  active: boolean
  query: string
  results: SearchResult[]
  selection: number
}

export interface PanelStatus {
  kind: 'connecting' | 'live' | 'refused' | 'failed' | 'closed'
  reason: string | null
  actions: readonly string[]
  frame: SceneFrame | null
  context: DiscussionContext | null
  search: SearchState
  breadcrumbs: readonly BreadcrumbLevel[]
  statusCode: SessionStatus | null
  view: 'source' | 'proposal'
  proposals: readonly ProposalEntry[]
  requests: readonly RequestStatusEntry[]
}

export interface FitInsets {
  readonly top: number
  readonly right: number
  readonly bottom: number
  readonly left: number
}

export interface PanelDeps {
  canvas: HTMLCanvasElement
  api: PanelRemoteApi
  paint?: (frame: SceneFrame, canvas: HTMLCanvasElement) => void
  onStatus?: (status: PanelStatus) => void
  owner?: () => PanelOwner
  language?: () => string
  fitInsets?: () => FitInsets
}

export interface KeyModifiers { control?: boolean; shift?: boolean }

export interface DrawerHook {
  open(): boolean
  close(): void
}

export interface LegendHook {
  isOpen(): boolean
  close(): void
}

type Listener = () => void

const ZOOM_STEP = 1.1
const SCROLL_UNIT = 48
const SCENE_BOUNDS_INSET = 16
const SCENE_OUTER_MARGIN = 40
const FIT_PADDING = 16
const IDLE_REPAINT_MS = 140
const ZOOM_MIN = 0.1
const ZOOM_MAX = 10
const ZERO_INSETS: FitInsets = { top: 0, right: 0, bottom: 0, left: 0 }

const EMPTY_SEARCH: SearchState = { active: false, query: '', results: [], selection: -1 }
const SINGLE_PACKAGE_DECLUTTER_MODES: readonly DeclutterMode[] = ['full', 'triangles', 'elements']

export class PanelController {
  private readonly canvas: HTMLCanvasElement
  private readonly api: PanelRemoteApi
  private readonly customPaint: ((frame: SceneFrame, canvas: HTMLCanvasElement) => void) | undefined
  private cachedTheme: ReturnType<typeof resolveTheme> | null = null
  private readonly onStatus: ((status: PanelStatus) => void) | undefined
  private abort: AbortController | null = null
  private stream: PanelStream | null = null
  private sessionId: string | null = null
  private owner: PanelOwner | null = null
  private readonly makeOwner: (() => PanelOwner) | undefined
  private readonly language: () => string
  private readonly measureFitInsets: (() => FitInsets) | undefined
  private sentLanguage: string | null = null
  private frame: SceneFrame | null = null
  private frameSeq = 0
  public get frameVersion(): number { return this.frameSeq }
  private cachedBounds: { world: SceneFrame['world']; edges: SceneFrame['edges']; value: { x0: number; y0: number; x1: number; y1: number } | null } | null = null
  private canvasBounds: { width: number; height: number } | null = null
  private lastMeasuredRect: { width: number; height: number } | null = null
  private pendingRaf: number | null = null
  private previewActive = false
  private idleRepaintTimer: ReturnType<typeof setTimeout> | null = null
  private pendingDeclutterFit = false
  private status: PanelStatus = { kind: 'connecting', reason: null, actions: [], frame: null, context: null,
    search: EMPTY_SEARCH, breadcrumbs: [], statusCode: null, view: 'source', proposals: [], requests: [] }
  private observer: MutationObserver | null = null
  private readonly listeners = new Set<Listener>()
  private mode = 'full'
  public get declutterMode(): string { return this.mode }
  private selectedHit: string | null = null
  public get selected(): string | null { return this.selectedHit }
  private drag: { x: number; y: number; moved: boolean } | null = null
  public get isDragging(): boolean { return this.drag !== null }
  private pointer: { x: number; y: number } | null = null
  private hoverHit: HoverHit | null = null
  private drawer: DrawerHook | null = null
  private legend: LegendHook | null = null
  private viewportTimer: ReturnType<typeof setTimeout> | null = null
  private viewportInFlight = false
  private pendingViewportIpc: { width: number; height: number } | null = null
  private lastSentViewport: { width: number; height: number } | null = null
  private cameraInFlight = false
  private queuedCamera: { camera: SceneFrame['camera']; gen: number } | null = null
  private cameraGen = 0
  private ackedCameraGen = 0
  private viewportSentAtCameraGen = 0
  private stateChangedSinceFrame = false
  private viewportOnlyFrame = false
  public get lastFrameViewportOnly(): boolean { return this.viewportOnlyFrame }

  public constructor(deps: PanelDeps) {
    this.canvas = deps.canvas
    this.api = deps.api
    this.customPaint = deps.paint
    this.onStatus = deps.onStatus
    this.makeOwner = deps.owner
    this.language = deps.language ?? (() => 'en')
    this.measureFitInsets = deps.fitInsets
  }

  public get current(): PanelStatus {
    return this.status
  }

  public subscribe(listener: Listener): () => void {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  public async open(sessionId: string): Promise<void> {
    const previous = this.sessionId
    const previousOwner = this.owner
    this.teardown()
    if (previous !== null && previous !== sessionId) this.sayClosed(previous, previousOwner)
    this.sessionId = sessionId
    const abort = new AbortController()
    this.abort = abort
    this.selectedHit = null
    this.publish({ kind: 'connecting', reason: null, actions: [], frame: this.frame, context: null,
      search: EMPTY_SEARCH, breadcrumbs: [], statusCode: null, view: 'source', proposals: [], requests: [] })
    this.observeTheme()
    const size = await this.measureViewport()
    this.setViewport(size.width, size.height)
    if (abort.signal.aborted) return
    this.owner = this.makeOwner && this.api.watchOwned && this.api.closeOwned ? this.makeOwner() : null
    this.sentLanguage = this.language()
    let stream = this.owner
      ? this.api.watchOwned!(sessionId, this.owner, this.sentLanguage)
      : this.api.watch(sessionId)
    this.stream = stream
    void (async () => {
      try {
        let received = false
        for (;;) {
          try {
            for await (const event of stream) {
              if (abort.signal.aborted) return
              received = true
              this.handle(event, abort.signal)
            }
            break
          } catch (error) {
            if (abort.signal.aborted || received || this.owner === null) throw error
            this.owner = null
            stream = this.api.watch(sessionId)
            this.stream = stream
          }
        }
        if (!abort.signal.aborted) this.patchStatus({ kind: 'closed', reason: null, actions: [], frame: this.frame })
      } catch (error) {
        if (abort.signal.aborted) return
        this.patchStatus({ kind: 'failed', reason: messageOf(error), actions: [], frame: this.frame })
      }
    })()
  }

  public async setLanguage(language: string): Promise<void> {
    if (this.sessionId === null || language === this.sentLanguage) return
    this.sentLanguage = language
    await this.send({ action: 'language', language })
  }

  public detach(): void {
    this.teardown()
    this.listeners.clear()
  }

  public close(): Promise<void> {
    const sessionId = this.sessionId
    const owner = this.owner
    this.teardown()
    this.patchStatus({ kind: 'closed', reason: null, actions: [], frame: this.frame, search: EMPTY_SEARCH })
    return sessionId !== null ? this.sayClosed(sessionId, owner) : Promise.resolve()
  }

  private sayClosed(sessionId: string, owner: PanelOwner | null): Promise<void> {
    try {
      const closing = owner ? this.api.closeOwned?.(sessionId, owner) : this.api.close?.(sessionId)
      return Promise.resolve(closing).then(() => {}, () => {})
    } catch {
      return Promise.resolve()
    }
  }

  private teardown(): void {
    this.abort?.abort()
    this.abort = null
    this.sessionId = null
    this.owner = null
    this.frameSeq = 0
    this.drag = null
    this.pendingDeclutterFit = false
    this.cancelScheduled()
    const stream = this.stream
    this.stream = null
    try { stream?.end?.() } catch {}
    try { stream?.dispose?.() } catch {}
    this.observer?.disconnect()
    this.observer = null
    this.cachedTheme = null
    this.lastMeasuredRect = null
    invalidateBitmapCache(this.canvas)
  }

  private viewCallbacks(): {
    raf: ((cb: FrameRequestCallback) => number) | null
    caf: ((id: number) => void) | null
  } {
    const view = this.canvas.ownerDocument?.defaultView as unknown as {
      requestAnimationFrame?: (cb: FrameRequestCallback) => number
      cancelAnimationFrame?: (id: number) => void
    } | null
    return {
      raf: typeof view?.requestAnimationFrame === 'function' ? view.requestAnimationFrame.bind(view) : null,
      caf: typeof view?.cancelAnimationFrame === 'function' ? view.cancelAnimationFrame.bind(view) : null,
    }
  }

  private clearPreview(): void {
    if (this.idleRepaintTimer !== null) {
      clearTimeout(this.idleRepaintTimer)
      this.idleRepaintTimer = null
    }
    this.previewActive = false
  }

  private cancelScheduled(): void {
    const { caf } = this.viewCallbacks()
    if (this.pendingRaf !== null) {
      caf?.(this.pendingRaf)
      this.pendingRaf = null
    }
    this.clearPreview()
    if (this.viewportTimer !== null) {
      clearTimeout(this.viewportTimer)
      this.viewportTimer = null
    }
    this.pendingViewportIpc = null
    this.viewportInFlight = false
    this.lastSentViewport = null
    this.cameraInFlight = false
    this.queuedCamera = null
    this.cameraGen = 0
    this.ackedCameraGen = 0
    this.viewportSentAtCameraGen = 0
    this.stateChangedSinceFrame = false
    this.viewportOnlyFrame = false
  }

  private flushCamera(): void {
    if (this.cameraInFlight || !this.queuedCamera) return
    const next = this.queuedCamera
    this.queuedCamera = null
    this.sendCamera(next.camera, next.gen)
  }

  private sendCamera(camera: SceneFrame['camera'], gen: number): void {
    if (this.cameraInFlight) {
      this.queuedCamera = { camera, gen }
      return
    }
    const binding = this.abort
    this.cameraInFlight = true
    this.queuedCamera = null
    void this.send({ action: 'camera', ...camera }).finally(() => {
      if (binding !== this.abort || binding?.signal.aborted) return
      this.cameraInFlight = false
      if (gen > this.ackedCameraGen) this.ackedCameraGen = gen
      const next = this.queuedCamera
      this.queuedCamera = null
      if (next) this.sendCamera(next.camera, next.gen)
    })
  }

  private bounds(): { width: number; height: number } {
    if (this.canvasBounds && this.canvasBounds.width > 0 && this.canvasBounds.height > 0) return this.canvasBounds
    const rect = this.canvas.getBoundingClientRect()
    if (rect.width > 0 && rect.height > 0) {
      this.lastMeasuredRect = { width: rect.width, height: rect.height }
      this.canvasBounds = { width: rect.width, height: rect.height }
      return this.canvasBounds
    }
    return rect
  }

  private resolveLiveViewport(frame: SceneFrame): { width: number; height: number } {
    const rect = typeof this.canvas.getBoundingClientRect === 'function' ? this.canvas.getBoundingClientRect() : null
    if (rect && rect.width > 0 && rect.height > 0) {
      const changed = !this.lastMeasuredRect
        || this.lastMeasuredRect.width !== rect.width
        || this.lastMeasuredRect.height !== rect.height
      if (changed) {
        this.lastMeasuredRect = { width: rect.width, height: rect.height }
        this.canvasBounds = { width: rect.width, height: rect.height }
        this.viewport = { width: rect.width, height: rect.height }
        return this.viewport
      }
    }
    return this.viewport ?? frame.viewport
  }

  public repaint(): void {
    invalidateBitmapCache(this.canvas)
    this.clearPreview()
    if (this.frame) this.drawNow(this.frame)
  }

  public onDprChange(): void {
    invalidateBitmapCache(this.canvas)
    this.clearPreview()
    if (this.frame) this.scheduleDraw()
  }

  private scheduleDraw(): void {
    const { raf } = this.viewCallbacks()
    if (!raf) {
      if (this.frame) this.drawNow(this.frame)
      return
    }
    if (this.pendingRaf !== null) return
    this.pendingRaf = raf(() => {
      this.pendingRaf = null
      if (this.frame) this.drawNow(this.frame)
    })
  }

  private drawNow(frame: SceneFrame): void {
    if (this.pendingRaf !== null) {
      this.viewCallbacks().caf?.(this.pendingRaf)
      this.pendingRaf = null
    }
    const effectiveViewport = this.resolveLiveViewport(frame)
    const effectiveFrame = frame.viewport.width !== effectiveViewport.width || frame.viewport.height !== effectiveViewport.height
      ? { ...frame, viewport: effectiveViewport }
      : frame
    const sceneKey = { world: effectiveFrame.world, edges: effectiveFrame.edges }
    if (!this.customPaint) {
      this.cachedTheme ??= resolveTheme(this.canvas)
      if (this.previewActive && paintAffinePreview(effectiveFrame, this.canvas, this.cachedTheme, effectiveViewport, sceneKey)) {
        return
      }
    }
    const bounds = this.bounds()
    const pointer = this.pointer && bounds.width > 0 && bounds.height > 0
      ? [this.pointer.x * effectiveFrame.viewport.width / bounds.width, this.pointer.y * effectiveFrame.viewport.height / bounds.height] as const
      : null
    const next = withHover(effectiveFrame, this.hoverHit, pointer)
    if (this.customPaint) {
      this.customPaint(next, this.canvas)
    } else {
      paintFrame(next, this.canvas, this.cachedTheme!, effectiveViewport, sceneKey)
    }
  }

  public async send(action: PanelAction): Promise<PanelAck | null> {
    if (this.sessionId === null) return null
    const binding = this.abort
    const result = await this.api.action(this.sessionId, action)
    if (binding !== this.abort || binding?.signal.aborted) return null
    return ackOf(result)
  }

  private updateCamera(camera: SceneFrame['camera'], immediate = false): void {
    if (!this.frame) return
    this.cameraGen += 1
    const gen = this.cameraGen
    const frame = { ...this.frame, camera }
    this.frame = frame
    this.publish({ ...this.status, frame })
    if (immediate) {
      this.clearPreview()
    } else {
      this.previewActive = true
      if (this.idleRepaintTimer !== null) clearTimeout(this.idleRepaintTimer)
      this.idleRepaintTimer = setTimeout(() => {
        this.idleRepaintTimer = null
        this.previewActive = false
        if (this.frame) this.drawNow(this.frame)
      }, IDLE_REPAINT_MS)
    }
    this.scheduleDraw()
    this.sendCamera(camera, gen)
  }

  private scheduleViewportIpc(size: { width: number; height: number }, immediate = false): void {
    const rounded = { width: Math.max(1, Math.round(size.width)), height: Math.max(1, Math.round(size.height)) }
    if (this.lastSentViewport && this.lastSentViewport.width === rounded.width && this.lastSentViewport.height === rounded.height && !this.pendingViewportIpc) {
      return
    }
    this.pendingViewportIpc = rounded
    if (this.viewportTimer !== null) {
      clearTimeout(this.viewportTimer)
      this.viewportTimer = null
    }
    if (immediate) {
      this.flushViewportIpc()
      return
    }
    this.viewportTimer = setTimeout(() => {
      this.viewportTimer = null
      this.flushViewportIpc()
    }, 64)
  }

  private flushViewportIpc(): void {
    if (this.viewportInFlight || !this.pendingViewportIpc || this.status.kind !== 'live') return
    const next = this.pendingViewportIpc
    this.pendingViewportIpc = null
    if (this.lastSentViewport && this.lastSentViewport.width === next.width && this.lastSentViewport.height === next.height) {
      return
    }
    const binding = this.abort
    this.viewportInFlight = true
    this.lastSentViewport = next
    this.viewportSentAtCameraGen = this.cameraGen
    void this.send({ action: 'viewport', viewport: next }).finally(() => {
      if (binding !== this.abort || binding?.signal.aborted) return
      this.viewportInFlight = false
      if (this.pendingViewportIpc && this.viewportTimer === null) {
        this.flushViewportIpc()
      }
    })
  }

  public setViewport(width: number, height: number): void {
    if (width <= 0 || height <= 0) return
    const nextViewport = { width, height }
    this.viewport = nextViewport
    this.canvasBounds = nextViewport
    const dpr = this.canvas.ownerDocument?.defaultView?.devicePixelRatio ?? 1
    const pixelWidth = Math.max(1, Math.round(width * dpr))
    const pixelHeight = Math.max(1, Math.round(height * dpr))
    if (this.canvas.width !== pixelWidth) this.canvas.width = pixelWidth
    if (this.canvas.height !== pixelHeight) this.canvas.height = pixelHeight
    this.clearPreview()
    if (this.frame) {
      this.frame = { ...this.frame, viewport: nextViewport }
      this.status = { ...this.status, frame: this.frame }
      this.drawNow(this.frame)
    }
    if (this.status.kind === 'live') {
      this.scheduleViewportIpc(nextViewport, !this.frame || this.lastSentViewport === null)
    }
  }

  private viewport: { width: number; height: number } | null = null

  public measureViewportSync(): { width: number; height: number } {
    const rect = this.canvas.getBoundingClientRect()
    if (rect.width > 0 && rect.height > 0) {
      const size = { width: rect.width, height: rect.height }
      this.lastMeasuredRect = size
      this.canvasBounds = size
      return size
    }
    this.canvasBounds = null
    return { width: 0, height: 0 }
  }

  public async measureViewport(): Promise<{ width: number; height: number }> {
    const size = this.measureViewportSync()
    return { width: size.width > 0 ? size.width : 1, height: size.height > 0 ? size.height : 1 }
  }

  private world(x: number, y: number): [number, number] | null {
    if (!this.frame) return null
    return cssToWorld(this.frame, this.bounds(), x, y)
  }

  public pointerDown(x: number, y: number): void {
    this.pointer = { x, y }
    if (this.status.search.active) return
    this.drag = { x, y, moved: false }
  }

  public pointerMove(x: number, y: number): void {
    this.pointer = { x, y }
    if (!this.drag || !this.frame || !this.viewport) return
    const dx = x - this.drag.x
    const dy = y - this.drag.y
    if (Math.abs(dx) < 2 && Math.abs(dy) < 2) return
    this.hoverHit = null
    this.drag = { x, y, moved: true }
    const zoom = this.frame.camera.zoom
    this.updateCamera({
      x: this.frame.camera.x - dx / zoom,
      y: this.frame.camera.y - dy / zoom,
      zoom,
    })
  }

  public pointerUp(x: number, y: number): void {
    const gesture = this.drag
    this.drag = null
    if (gesture?.moved) {
      this.flushCamera()
      if (this.previewActive) {
        this.clearPreview()
        if (this.frame) this.drawNow(this.frame)
      }
    }
    if (!gesture || gesture.moved || this.status.search.active) return
    const world = this.world(x, y)
    if (world) void this.send({ action: 'select', at: world })
  }

  public pointerCancel(): void {
    const gesture = this.drag
    this.drag = null
    if (gesture?.moved) {
      this.flushCamera()
      if (this.previewActive) {
        this.clearPreview()
        if (this.frame) this.drawNow(this.frame)
      }
    }
  }

  public doubleClick(x: number, y: number): void {
    if (this.status.search.active) return
    const world = this.world(x, y)
    if (world) void this.send({ action: 'drill-in', at: world })
  }

  public hover(x: number, y: number): void {
    this.pointer = { x, y }
    if (!this.frame) return
    const world = cssToWorld(this.frame, this.bounds(), x, y)
    const hit = world ? hoverAt(this.frame, world) : null
    const followsPointer = showsPopup(this.frame, hit)
    if (sameHover(hit, this.hoverHit) && !followsPointer) return
    this.hoverHit = hit
    this.scheduleDraw()
  }

  public hoverEnd(): void {
    if (this.hoverHit === null) return
    this.hoverHit = null
    if (this.frame) this.scheduleDraw()
  }

  public wheel(x: number, y: number, delta: number, modifiers: KeyModifiers = {}, horizontalDelta = 0): void {
    this.pointer = { x, y }
    if (!this.frame || !this.viewport || this.status.search.active) return
    if (modifiers.control) {
      this.zoomAt(ZOOM_STEP ** delta, x, y)
    } else {
      const amount = horizontalDelta !== 0 ? horizontalDelta : delta
      if (amount !== 0) this.scroll(-amount, horizontalDelta !== 0 || modifiers.shift === true)
    }
  }

  public zoomAt(factor: number, x: number, y: number): void {
    if (!this.frame) return
    const old = this.frame.camera.zoom
    const zoom = Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, old * factor))
    this.updateCamera({
      x: this.frame.camera.x + x / old - x / zoom,
      y: this.frame.camera.y + y / old - y / zoom,
      zoom,
    })
  }

  private sceneBounds(frame: SceneFrame | null = this.frame): { x0: number; y0: number; x1: number; y1: number } | null {
    if (!frame) return null
    if (this.cachedBounds && this.cachedBounds.world === frame.world && this.cachedBounds.edges === frame.edges) {
      return this.cachedBounds.value
    }
    let x0 = Infinity; let y0 = Infinity; let x1 = -Infinity; let y1 = -Infinity
    const includePoint = (x: number, y: number): void => {
      x0 = Math.min(x0, x); y0 = Math.min(y0, y)
      x1 = Math.max(x1, x); y1 = Math.max(y1, y)
    }
    for (const item of frame.world) {
      const b = item.bounds
      if (!b) continue
      x0 = Math.min(x0, b.x); y0 = Math.min(y0, b.y)
      x1 = Math.max(x1, b.x + b.w); y1 = Math.max(y1, b.y + b.h)
    }
    for (const edge of frame.edges) {
      if (edge.kind === 'stroke' || edge.kind === 'indicator') {
        for (const [x, y] of edge.points) includePoint(x, y)
      } else if (edge.kind === 'head') {
        includePoint(edge.tip[0], edge.tip[1])
        includePoint(edge.behind[0], edge.behind[1])
      }
    }
    const value = Number.isFinite(x0) ? { x0, y0, x1, y1 } : null
    this.cachedBounds = { world: frame.world, edges: frame.edges, value }
    return value
  }

  public fitCamera(frame: SceneFrame, insets?: FitInsets): SceneFrame['camera'] | null {
    const viewport = this.viewport ?? frame.viewport
    if (!(viewport.width > 0) || !(viewport.height > 0)) return null
    const bounds = this.sceneBounds(frame)
    if (!bounds) return null
    const { width: vw, height: vh } = viewport
    const resolved = insets ?? this.measureFitInsets?.() ?? ZERO_INSETS
    const top = Math.max(0, Number.isFinite(resolved.top) ? resolved.top : 0)
    const right = Math.max(0, Number.isFinite(resolved.right) ? resolved.right : 0)
    const bottom = Math.max(0, Number.isFinite(resolved.bottom) ? resolved.bottom : 0)
    const left = Math.max(0, Number.isFinite(resolved.left) ? resolved.left : 0)
    const bboxW = Math.max(1, bounds.x1 - bounds.x0)
    const bboxH = Math.max(1, bounds.y1 - bounds.y0)
    const availW = Math.max(1, vw - left - right - 2 * FIT_PADDING)
    const availH = Math.max(1, vh - top - bottom - 2 * FIT_PADDING)
    const zoom = Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, Math.min(availW / bboxW, availH / bboxH, 1)))
    const cx = (bounds.x0 + bounds.x1) / 2
    const cy = (bounds.y0 + bounds.y1) / 2
    const usableCenterX = left + FIT_PADDING + availW / 2
    const usableCenterY = top + FIT_PADDING + availH / 2
    return {
      x: cx - usableCenterX / zoom,
      y: cy - usableCenterY / zoom,
      zoom,
    }
  }

  public scroll(amount: number, horizontal: boolean): void {
    if (!this.frame || !this.viewport) return
    const camera = this.frame.camera
    const bounds = this.sceneBounds()
    const zoom = camera.zoom
    const margin = SCENE_BOUNDS_INSET + SCENE_OUTER_MARGIN
    const minimum = bounds ? Math.min(0, (horizontal ? bounds.x0 : bounds.y0) - margin) : 0
    const span = bounds ? (horizontal ? bounds.x1 : bounds.y1) + margin : (horizontal ? 800 : 600)
    const visible = (horizontal ? this.viewport.width : this.viewport.height) / zoom
    const maximum = Math.max(minimum, span - visible)
    const current = horizontal ? camera.x : camera.y
    const value = Math.max(minimum, Math.min(maximum, current + amount * SCROLL_UNIT / zoom))
    this.updateCamera({ ...camera, ...(horizontal ? { x: value } : { y: value }) })
  }

  public fit(insets?: FitInsets): void {
    if (!this.frame) return
    const camera = this.fitCamera(this.frame, insets)
    if (camera) this.updateCamera(camera, true)
  }

  public hit(x: number, y: number): string | null {
    const world = this.world(x, y)
    return world && this.frame ? hitTest(this.frame, world) : null
  }

  private hasBack(): boolean {
    return this.status.breadcrumbs.length > 1
  }

  public async back(): Promise<PanelAck | null> {
    return this.send({ action: 'back' })
  }

  public async backTo(target: string | null): Promise<PanelAck | null> {
    return this.send({ action: 'back', target })
  }

  private declutterCycle(): readonly DeclutterMode[] {
    if (!this.frame) return DECLUTTER_MODES
    let packages = 0
    for (const item of this.frame.world) {
      if (item.kind === 'package' && ++packages > 1) return DECLUTTER_MODES
    }
    return SINGLE_PACKAGE_DECLUTTER_MODES
  }

  public nextDeclutter(direction: 1 | -1 = 1): DeclutterMode {
    const cycle = this.declutterCycle()
    const index = DECLUTTER_MODES.indexOf(this.mode as DeclutterMode)
    const start = index >= 0 ? index : 0
    for (let step = 1; step <= DECLUTTER_MODES.length; step += 1) {
      const candidate = DECLUTTER_MODES[(start + direction * step + DECLUTTER_MODES.length * 2) % DECLUTTER_MODES.length]!
      if (cycle.includes(candidate)) return candidate
    }
    return cycle[0]!
  }

  public async cycleDeclutter(direction: 1 | -1 = 1): Promise<void> {
    await this.setDeclutter(this.nextDeclutter(direction))
  }

  public async setDeclutter(mode: DeclutterMode): Promise<void> {
    this.pendingDeclutterFit = true
    const ack = await this.send({ action: 'declutter', mode })
    if (!ack?.accepted) {
      this.pendingDeclutterFit = false
      return
    }
    this.mode = mode
    this.patchStatus({})
    try {
      await this.send({ action: 'save' })
    } catch {
    }
  }

  public async namespaceTree(): Promise<PanelAck | null> {
    return this.send({ action: 'namespace-tree' })
  }

  public setDrawer(drawer: DrawerHook | null): void {
    this.drawer = drawer
  }

  public setLegend(legend: LegendHook | null): void {
    this.legend = legend
  }

  public escape(): void {
    if (this.status.search.active) {
      this.closeSearch()
    } else if (this.legend?.isOpen()) {
      this.legend.close()
    } else if (this.drawer?.open()) {
      this.drawer.close()
    } else if (this.hasBack()) {
      void this.back()
    } else {
      void this.send({ action: 'select', at: null })
    }
  }

  public openSearch(): void {
    this.publish({ ...this.status, search: { ...this.status.search, active: true } })
  }

  public closeSearch(): void {
    this.drag = null
    this.publish({ ...this.status, search: { ...this.status.search, active: false } })
  }

  public setSearchQuery(query: string): void {
    this.publish({ ...this.status, search: { ...this.status.search, active: true, query, selection: -1 } })
    void this.send({ action: 'search', query })
  }

  public moveSearch(delta: number): void {
    const search = this.status.search
    if (!search.results.length) return
    const selection = Math.max(0, Math.min(search.results.length - 1, search.selection + delta))
    this.publish({ ...this.status, search: { ...search, selection } })
  }

  public activateSearch(): void {
    const index = this.status.search.selection >= 0 ? this.status.search.selection : 0
    const result = this.status.search.results[index]
    if (result) void this.send({ action: 'locate', id: result.id })
  }

  public key(key: string, modifiers: KeyModifiers = {}): boolean {
    const k = key.toLowerCase()
    const control = modifiers.control === true
    if (this.status.search.active) {
      if (k === 'escape') this.closeSearch()
      else if (k === 'arrowdown') this.moveSearch(1)
      else if (k === 'arrowup') this.moveSearch(-1)
      else if (k === 'enter') this.activateSearch()
      return true
    }
    if (control && k === 'f') { this.openSearch(); return true }
    if (control && (k === '0' || k === 'kp0')) { this.fit(); return true }
    if (control && (k === '=' || k === '+' || k === 'kp+')) { this.zoomBy(ZOOM_STEP); return true }
    if (control && (k === '-' || k === '_' || k === 'kp-')) { this.zoomBy(1 / ZOOM_STEP); return true }
    if (control) return false
    if (k === 'p') { void this.namespaceTree(); return true }
    if (k === 'r') { void this.send({ action: 'reload' }); return true }
    if (k === 'escape') { this.escape(); return true }
    if (k === 'arrowleft') { this.scroll(-2, true); return true }
    if (k === 'arrowright') { this.scroll(2, true); return true }
    if (k === 'arrowup') { this.scroll(-2, false); return true }
    if (k === 'arrowdown') { this.scroll(2, false); return true }
    return false
  }

  private zoomBy(factor: number): void {
    const anchor = this.pointer ?? (this.viewport ? { x: this.viewport.width / 2, y: this.viewport.height / 2 } : { x: 0, y: 0 })
    this.zoomAt(factor, anchor.x, anchor.y)
  }

  private handle(event: PanelEvent, signal: AbortSignal): void {
    switch (event.kind) {
      case 'ready':
        this.patchStatus({ kind: 'live', reason: null, actions: event.actions, frame: this.frame })
        if (this.viewport) this.scheduleViewportIpc(this.viewport, true)
        return
      case 'state':
        this.stateChangedSinceFrame = true
        this.mode = event.state.declutter?.replace(/^:/, '') ?? 'full'
        this.selectedHit = event.state.selected
        this.patchStatus({
          breadcrumbs: event.breadcrumbs, statusCode: event.status,
          view: event.state.proposalId ? 'proposal' : 'source', proposals: event.proposals,
        })
        return
      case 'frame': {
        let frame = event.frame
        let fitted = false
        if (this.pendingDeclutterFit) {
          this.pendingDeclutterFit = false
          const camera = this.fitCamera(frame)
          if (camera) {
            frame = { ...frame, camera }
            fitted = true
          }
        }
        const hasPendingCamera = this.drag !== null
          || this.cameraInFlight
          || this.queuedCamera !== null
          || this.ackedCameraGen < this.cameraGen
        const staleViewportCamera = !this.stateChangedSinceFrame
          && this.frame !== null
          && this.viewportSentAtCameraGen < this.cameraGen
        if (!fitted && (hasPendingCamera || staleViewportCamera) && this.frame) {
          frame = { ...frame, camera: this.frame.camera }
        } else if (!fitted) {
          this.ackedCameraGen = this.cameraGen
        }
        if (this.viewport) {
          frame = { ...frame, viewport: this.viewport }
        }
        const wasViewportOnly = !this.stateChangedSinceFrame && this.frame !== null && !fitted
        this.viewportOnlyFrame = wasViewportOnly
        this.stateChangedSinceFrame = false
        const sceneChanged = !this.frame || this.frame.world !== frame.world || this.frame.edges !== frame.edges
        if (sceneChanged || fitted) this.clearPreview()
        this.frame = frame
        this.frameSeq += 1
        this.patchStatus({
          kind: 'live', reason: null, frame,
          context: this.status.context ?? { kind: 'real', edn: '{:context :real}' },
        })
        this.drawNow(frame)
        if (fitted) {
          this.cameraGen += 1
          this.sendCamera(frame.camera, this.cameraGen)
        }
        return
      }
      case 'context':
        this.patchStatus({ context: event.context })
        return
      case 'request-status':
        this.patchStatus({ requests: event.requests })
        return
      case 'search': {
        const search = this.status.search
        const selection = Math.max(-1, Math.min(search.selection, event.results.length - 1))
        this.patchStatus({ search: { ...search, query: event.query, results: event.results, selection } })
        return
      }
      case 'refused':
        this.patchStatus({ kind: 'refused', reason: event.reason, actions: [], frame: this.frame })
        return
      case 'failed':
        this.patchStatus({ kind: 'failed', reason: event.reason, actions: [], frame: this.frame })
        return
      default:
        if (signal.aborted) return
        return
    }
  }

  private patchStatus(patch: Partial<PanelStatus>): void {
    this.publish({ ...this.status, ...patch })
  }

  private publish(status: PanelStatus): void {
    this.status = status
    this.onStatus?.(status)
    for (const listener of this.listeners) listener()
  }

  private observeTheme(): void {
    const body = this.canvas.ownerDocument?.body
    const MutationObserverCtor = this.canvas.ownerDocument?.defaultView?.MutationObserver
    if (!body || !MutationObserverCtor) return
    this.observer?.disconnect()
    this.observer = new MutationObserverCtor(() => {
      this.cachedTheme = null
      this.repaint()
    })
    this.observer.observe(body, { attributes: true, attributeFilter: ['data-ds-dark-theme', 'data-theme', 'class', 'style'] })
  }
}

function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

function ackOf(result: unknown): PanelAck | null {
  if (result && typeof result === 'object' && 'ok' in result) {
    const envelope = result as { ok: boolean; value?: unknown; error?: { message?: string } }
    if (!envelope.ok) return { accepted: false, reason: envelope.error?.message ?? null }
    return (envelope.value as PanelAck | undefined) ?? null
  }
  return (result as PanelAck | null) ?? null
}
