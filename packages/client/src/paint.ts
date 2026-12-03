import type { FrameColor, SceneFrame } from '@dsh-uml-viewer/contracts'
import { boundsOfPoints, cornerPx, estimateW, fittedSize, fontPx, inViewport, measureFor, rectVisible, truncateText, viewTransform, worldToScreen,
  type Measure, type ViewTransform, type WorldBounds } from './fit.js'
import { resolveTheme, type Theme } from './theme.js'

export const FONT_STACK = '"UML Viewer Sarasa", "Sarasa Mono SC", monospace'
const OVAL_TEXT_BUDGET_RATIO = 0.86
const OVAL_MIN_FONT_RATIO = 0.8

interface CachedBitmap {
  canvas: HTMLCanvasElement
  camera: SceneFrame['camera']
  viewport: { width: number; height: number }
  dpr: number
  frameRef: SceneFrame
  world: SceneFrame['world']
  edges: SceneFrame['edges']
  lod: SceneFrame['lod']
}

const bitmapCache = new WeakMap<HTMLCanvasElement, CachedBitmap>()

export function invalidateBitmapCache(canvas: HTMLCanvasElement): void {
  bitmapCache.delete(canvas)
}

interface Painter {
  ctx: CanvasRenderingContext2D
  view: ViewTransform
  width: number
  height: number
  theme: Theme
  measure: Measure
  measureText: (size: number, text: string) => number
  frame: SceneFrame
  lod: SceneFrame['lod']
  dim: number
  ovalOwners: ReadonlySet<string>
  deferred: (() => void)[] | null
}

const edgeBoundsCache = new WeakMap<SceneFrame['edges'], readonly (WorldBounds | null)[]>()
const ovalOwnersCache = new WeakMap<SceneFrame['world'], ReadonlySet<string>>()

function ovalOwnersOf(world: SceneFrame['world']): ReadonlySet<string> {
  let cached = ovalOwnersCache.get(world)
  if (cached) return cached
  const owners = new Set<string>()
  for (const item of world) {
    if (item.kind === 'class' && item.shape === 'oval') owners.add(item.id)
  }
  ovalOwnersCache.set(world, owners)
  return owners
}

function edgeBoundsFor(edges: SceneFrame['edges']): readonly (WorldBounds | null)[] {
  let cached = edgeBoundsCache.get(edges)
  if (cached) return cached
  cached = edges.map(edge => (edge.kind === 'head' ? null : boundsOfPoints(edge.points)))
  edgeBoundsCache.set(edges, cached)
  return cached
}

function atOrBelow(lod: SceneFrame['lod'], tier: 'blocks' | 'frames' | 'full'): boolean {
  return lod === 'blocks' ? tier === 'blocks' : lod === 'frames' ? tier !== 'full' : true
}

function colorOf(theme: Theme, c: FrameColor): string {
  return theme.frame(c.role, c.grade ?? null, c.ratio ?? null)
}

export function tierOf(frame: SceneFrame): SceneFrame['lod'] {
  const zoom = frame.camera.zoom > 0 ? frame.camera.zoom : 1
  if (zoom < frame.style.lodZoom.frames) return 'blocks'
  if (zoom < frame.style.lodZoom.full) return 'frames'
  return 'full'
}

function dimAlpha(frame: SceneFrame): number {
  return Math.max(0, Math.min(1, frame.style.dimAlpha / 255))
}

function roundRect(ctx: CanvasRenderingContext2D, x: number, y: number, w: number, h: number, r: number): void {
  const rr = Math.max(0, Math.min(r, Math.min(w, h) / 2))
  ctx.beginPath()
  ctx.moveTo(x + rr, y)
  ctx.arcTo(x + w, y, x + w, y + h, rr)
  ctx.arcTo(x + w, y + h, x, y + h, rr)
  ctx.arcTo(x, y + h, x, y, rr)
  ctx.arcTo(x, y, x + w, y, rr)
  ctx.closePath()
}

function box(
  p: Painter,
  x: number,
  y: number,
  w: number,
  h: number,
  corner: number,
  fill: string,
  stroke: string,
  lineWidth: number,
  dashed: boolean,
): void {
  const { ctx, frame } = p
  ctx.setLineDash([])
  ctx.fillStyle = fill
  roundRect(ctx, x, y, w, h, corner)
  ctx.fill()
  ctx.strokeStyle = stroke
  ctx.lineWidth = lineWidth
  if (dashed) {
    ctx.setLineDash([frame.style.widths.dash, frame.style.widths.dashGap])
    ctx.beginPath()
    ctx.moveTo(x, y)
    ctx.lineTo(x + w, y)
    ctx.lineTo(x + w, y + h)
    ctx.lineTo(x, y + h)
    ctx.closePath()
    ctx.stroke()
    ctx.setLineDash([])
    return
  }
  const inset = Math.min(lineWidth / 2, w / 2, h / 2)
  roundRect(ctx, x + inset, y + inset, w - 2 * inset, h - 2 * inset, Math.max(0, corner - inset))
  ctx.stroke()
}

function polyline(ctx: CanvasRenderingContext2D, view: ViewTransform, points: readonly (readonly [number, number])[]): void {
  ctx.beginPath()
  let first = true
  for (const point of points) {
    const [sx, sy] = worldToScreen(view, point[0], point[1])
    if (first) {
      ctx.moveTo(sx, sy)
      first = false
    } else {
      ctx.lineTo(sx, sy)
    }
  }
}

function decimateEdgePoints(frame: SceneFrame, zoom: number, points: readonly (readonly [number, number])[]): readonly (readonly [number, number])[] {
  if (tierOf(frame) !== 'frames' || points.length <= 2) return points
  const octave = Math.log2(zoom) * 4
  const step = Math.sign(octave) * Math.round(Math.abs(octave))
  const stepZoom = Math.pow(2, step / 4)
  const minDist = frame.style.edgeDecimatePx / stepZoom
  const tolerance = 0.5 / stepZoom
  const out = [points[0]!]
  for (let i = 1; i < points.length - 1; i += 1) {
    const last = out[out.length - 1]!
    const p = points[i]!
    const next = points[i + 1]!
    const [px, py] = [p[0] - last[0], p[1] - last[1]]
    if (px * px + py * py < minDist * minDist) continue
    const [dx, dy] = [next[0] - last[0], next[1] - last[1]]
    const len = Math.sqrt(dx * dx + dy * dy)
    if (len > 0 && Math.abs(px * dy - py * dx) / len < tolerance) continue
    out.push(p)
  }
  out.push(points[points.length - 1]!)
  return out
}

function headVertices(tx: number, ty: number, bx: number, by: number, len: number): {
  a: [number, number]
  c: [number, number]
  back: [number, number]
} {
  let dx = tx - bx
  let dy = ty - by
  const dist = Math.sqrt(dx * dx + dy * dy)
  if (dist === 0) {
    dx = 1
    dy = 0
  } else {
    dx /= dist
    dy /= dist
  }
  const sin = Math.sin(Math.PI / 9)
  const cos = Math.cos(Math.PI / 9)
  return {
    a: [tx - len * (dx * cos - dy * sin), ty - len * (dy * cos + dx * sin)],
    c: [tx - len * (dx * cos + dy * sin), ty - len * (dy * cos - dx * sin)],
    back: [tx - len * dx, ty - len * dy],
  }
}

function arrowheadOpen(ctx: CanvasRenderingContext2D, tx: number, ty: number, bx: number, by: number, len: number): void {
  const { a, c } = headVertices(tx, ty, bx, by, len)
  for (const [wx, wy] of [a, c]) {
    ctx.beginPath()
    ctx.moveTo(tx, ty)
    ctx.lineTo(wx, wy)
    ctx.stroke()
  }
}

function headPath(ctx: CanvasRenderingContext2D, tx: number, ty: number, bx: number, by: number, len: number, diamond: boolean): void {
  const { a, c, back } = headVertices(tx, ty, bx, by, len)
  ctx.beginPath()
  ctx.moveTo(tx, ty)
  ctx.lineTo(a[0], a[1])
  if (diamond) ctx.lineTo(back[0], back[1])
  ctx.lineTo(c[0], c[1])
  ctx.closePath()
}

interface TextOptions {
  bold?: boolean
  italic?: boolean
  align?: 'left' | 'center' | 'right'
  baseline?: 'top' | 'middle'
}

function text(p: Painter, value: string, x: number, y: number, px: number, color: string, opts: TextOptions = {}): void {
  const { ctx } = p
  if (px < p.frame.style.minTextPx) return
  ctx.font = `${opts.italic ? 'italic ' : ''}${px}px ${FONT_STACK}`
  ctx.fillStyle = color
  ctx.textBaseline = opts.baseline ?? 'middle'
  ctx.textAlign = opts.align ?? 'left'
  ctx.fillText(value, x, y)
  if (opts.bold) {
    ctx.fillText(value, x + px * 0.05, y)
  }
}

function label(
  p: Painter,
  value: string,
  x: number,
  y: number,
  px: number,
  color: string,
  opts: TextOptions & { budget?: number } = {},
): void {
  if (value === '' || px < 1) return
  const size = opts.budget === undefined
    ? px
    : fittedSize(p.measureText, px, value, opts.budget, opts.bold ?? false, opts.italic ?? false)
  text(p, value, x, y, size, color, { ...opts, baseline: 'top' })
}

function canvasMetrics(
  frame: SceneFrame,
  canvas: HTMLCanvasElement,
  viewport?: { width: number; height: number },
): { rw: number; rh: number; dpr: number; pixelWidth: number; pixelHeight: number; scaleX: number; scaleY: number } {
  const doc = canvas.ownerDocument
  const dpr = doc?.defaultView?.devicePixelRatio ?? 1
  const liveRect = viewport && viewport.width > 0 && viewport.height > 0
    ? viewport
    : typeof canvas.getBoundingClientRect === 'function'
      ? canvas.getBoundingClientRect()
      : null
  const rw = liveRect && liveRect.width > 0 ? liveRect.width : Math.max(1, frame.viewport.width)
  const rh = liveRect && liveRect.height > 0 ? liveRect.height : Math.max(1, frame.viewport.height)
  const pixelWidth = Math.max(1, Math.round(rw * dpr))
  const pixelHeight = Math.max(1, Math.round(rh * dpr))
  return { rw, rh, dpr, pixelWidth, pixelHeight, scaleX: pixelWidth / rw, scaleY: pixelHeight / rh }
}

export interface SceneKey {
  readonly world: SceneFrame['world']
  readonly edges: SceneFrame['edges']
}

export function paintAffinePreview(
  frame: SceneFrame,
  canvas: HTMLCanvasElement,
  resolvedTheme?: Theme,
  viewport?: { width: number; height: number },
  sceneKey?: SceneKey,
): boolean {
  const cached = bitmapCache.get(canvas)
  const worldKey = sceneKey?.world ?? frame.world
  const edgesKey = sceneKey?.edges ?? frame.edges
  if (!cached || cached.world !== worldKey || cached.edges !== edgesKey) return false
  const lod = tierOf(frame)
  if (cached.lod !== lod) return false
  const ctx = canvas.getContext('2d')
  if (!ctx || typeof ctx.drawImage !== 'function') return false
  const { rw, rh, dpr, pixelWidth, pixelHeight, scaleX, scaleY } = canvasMetrics(frame, canvas, viewport)
  if (cached.dpr !== dpr || cached.viewport.width !== rw || cached.viewport.height !== rh) return false
  if (canvas.width !== pixelWidth || canvas.height !== pixelHeight) return false

  ctx.setTransform(scaleX, 0, 0, scaleY, 0, 0)
  const theme = resolvedTheme ?? resolveTheme(canvas)
  ctx.globalAlpha = 1
  ctx.setLineDash([])
  ctx.fillStyle = theme.frame('canvas')
  ctx.fillRect(0, 0, rw, rh)

  const scale = frame.camera.zoom / cached.camera.zoom
  const tx = (cached.camera.x - frame.camera.x) * frame.camera.zoom
  const ty = (cached.camera.y - frame.camera.y) * frame.camera.zoom
  ctx.setTransform(scaleX * scale, 0, 0, scaleY * scale, scaleX * tx, scaleY * ty)
  ctx.drawImage(cached.canvas, 0, 0, cached.viewport.width, cached.viewport.height)
  ctx.setTransform(scaleX, 0, 0, scaleY, 0, 0)
  if (frame.chrome.length > 0) {
    const view = viewTransform(frame, rw, rh)
    const measure = measureFor(ctx)
    const p: Painter = {
      ctx, view, width: rw, height: rh, theme,
      measure, measureText: (size, value) => measure.measure(size, value),
      frame, lod, dim: dimAlpha(frame), ovalOwners: ovalOwnersOf(frame.world), deferred: null,
    }
    for (const item of frame.chrome) paintChrome(p, item)
  }
  return true
}

export function paintFrame(
  frame: SceneFrame,
  canvas: HTMLCanvasElement,
  resolvedTheme?: Theme,
  viewport?: { width: number; height: number },
  sceneKey?: SceneKey,
): void {
  const ctx = canvas.getContext('2d')
  if (!ctx) return
  const doc = canvas.ownerDocument
  const { rw, rh, dpr, pixelWidth, pixelHeight, scaleX, scaleY } = canvasMetrics(frame, canvas, viewport)
  const worldKey = sceneKey?.world ?? frame.world
  const edgesKey = sceneKey?.edges ?? frame.edges
  if (canvas.width !== pixelWidth) canvas.width = pixelWidth
  if (canvas.height !== pixelHeight) canvas.height = pixelHeight
  ctx.setTransform(scaleX, 0, 0, scaleY, 0, 0)

  const theme = resolvedTheme ?? resolveTheme(canvas)
  const view = viewTransform(frame, rw, rh)
  const lod = tierOf(frame)
  const measure = measureFor(ctx)
  const p: Painter = {
    ctx, view, width: rw, height: rh, theme,
    measure, measureText: (size, value) => measure.measure(size, value),
    frame, lod, dim: dimAlpha(frame), ovalOwners: ovalOwnersOf(frame.world), deferred: lod === 'full' ? null : [],
  }

  ctx.globalAlpha = 1
  ctx.setLineDash([])
  ctx.fillStyle = theme.frame('canvas')
  ctx.fillRect(0, 0, p.width, p.height)

  for (const item of frame.world) paintWorld(p, item)
  for (const draw of p.deferred ?? []) draw()
  const edgeBounds = edgeBoundsFor(frame.edges)
  for (let i = 0; i < frame.edges.length; i += 1) paintEdge(p, frame.edges[i]!, edgeBounds[i] ?? null)

  if (doc && typeof doc.createElement === 'function') {
    let cached = bitmapCache.get(canvas)
    if (!cached) {
      const offscreen = doc.createElement('canvas')
      cached = {
        canvas: offscreen,
        camera: { ...frame.camera },
        viewport: { width: rw, height: rh },
        dpr,
        frameRef: frame,
        world: worldKey,
        edges: edgesKey,
        lod,
      }
      bitmapCache.set(canvas, cached)
    }
    if (cached.canvas.width !== canvas.width) cached.canvas.width = canvas.width
    if (cached.canvas.height !== canvas.height) cached.canvas.height = canvas.height
    const octx = cached.canvas.getContext('2d')
    if (octx && typeof octx.drawImage === 'function') {
      octx.setTransform(1, 0, 0, 1, 0, 0)
      octx.clearRect(0, 0, cached.canvas.width, cached.canvas.height)
      octx.drawImage(canvas, 0, 0)
      cached.camera = { ...frame.camera }
      cached.viewport = { width: rw, height: rh }
      cached.dpr = dpr
      cached.frameRef = frame
      cached.world = worldKey
      cached.edges = edgesKey
      cached.lod = lod
    }
  }

  for (const item of frame.chrome) paintChrome(p, item)
}

function paintWorld(p: Painter, item: SceneFrame['world'][number]): void {
  const { ctx, view, theme, frame, lod, dim, width, height } = p
  const zoom = view.zoom
  const alpha = item.dimmed ? dim : 1

  switch (item.kind) {
    case 'package': {
      if (!atOrBelow(lod, 'blocks')) return
      if (!rectVisible(view, item.rect.w, item.rect.h)) return
      const [sx, sy] = worldToScreen(view, item.rect.x, item.rect.y)
      const sw = item.rect.w * zoom
      const sh = item.rect.h * zoom
      if (!inViewport(sx, sy, sw, sh, width, height, item.strokeWidth + 2)) return
      ctx.globalAlpha = alpha
      box(p, sx, sy, sw, sh, cornerPx(frame.style.radius.package, zoom),
        colorOf(theme, item.fill), colorOf(theme, item.stroke), item.strokeWidth, item.missing)
      if (item.text !== null) {
        label(p, item.text, sx + 12 * zoom, sy + 8 * zoom, fontPx(item.size, zoom), colorOf(theme, item.ink),
          { italic: true, budget: item.maxW * zoom })
      }
      ctx.globalAlpha = 1
      return
    }
    case 'class': {
      if (!atOrBelow(lod, 'blocks')) return
      if (!rectVisible(view, item.rect.w, item.rect.h)) return
      const [sx, sy] = worldToScreen(view, item.rect.x, item.rect.y)
      const sw = item.rect.w * zoom
      const sh = item.rect.h * zoom
      if (!inViewport(sx, sy, sw, sh, width, height, item.strokeWidth + 2)) return
      ctx.globalAlpha = alpha
      if (item.shape === 'oval') {
        ctx.setLineDash([])
        ctx.fillStyle = colorOf(theme, item.fill)
        ctx.strokeStyle = colorOf(theme, item.stroke)
        ctx.lineWidth = item.strokeWidth
        ctx.beginPath()
        ctx.ellipse(sx + sw / 2, sy + sh / 2, sw / 2, sh / 2, 0, 0, Math.PI * 2)
        ctx.fill()
        ctx.stroke()
      } else {
        box(p, sx, sy, sw, sh, cornerPx(frame.style.radius.class, zoom), colorOf(theme, item.fill), colorOf(theme, item.stroke),
          item.strokeWidth, item.missing)
      }
      ctx.globalAlpha = 1
      return
    }
    case 'quality': {
      if (!atOrBelow(lod, 'frames')) return
      const [cx, cy] = worldToScreen(view, item.center[0], item.center[1])
      const radius = item.radius * zoom
      if (!inViewport(cx - radius, cy - radius, radius * 2, radius * 2, width, height, frame.style.widths.dot + 2)) return
      ctx.globalAlpha = alpha
      ctx.fillStyle = colorOf(theme, item.fill)
      ctx.strokeStyle = colorOf(theme, item.stroke)
      ctx.lineWidth = frame.style.widths.dot
      ctx.beginPath()
      ctx.arc(cx, cy, radius, 0, Math.PI * 2)
      ctx.fill()
      ctx.stroke()
      if (lod === 'full') {
        text(p, item.text, cx, cy, fontPx(frame.style.fonts.badge, zoom), colorOf(theme, item.ink), { align: 'center' })
      }
      ctx.globalAlpha = 1
      return
    }
    case 'marker':
    case 'level': {
      if (lod !== 'full') return
      const [sx, sy] = worldToScreen(view, item.at[0], item.at[1])
      const px = fontPx(item.size, zoom)
      const estW = estimateW(item.text, px) * 1.25
      if (!inViewport(sx, sy, estW, px * 1.5, width, height, 4)) return
      ctx.globalAlpha = alpha
      label(p, item.text, sx, sy, px, colorOf(theme, item.ink))
      ctx.globalAlpha = 1
      return
    }
    case 'band':
    case 'rule': {
      if (lod !== 'full') return
      const [fx, fy] = worldToScreen(view, item.from[0], item.from[1])
      const [tx, ty] = worldToScreen(view, item.to[0], item.to[1])
      const lineWidth = item.kind === 'band' ? frame.style.widths.band : frame.style.widths.rule
      if (!inViewport(Math.min(fx, tx), Math.min(fy, ty), Math.abs(tx - fx), Math.abs(ty - fy), width, height, lineWidth + 2)) return
      ctx.globalAlpha = alpha
      ctx.strokeStyle = colorOf(theme, item.stroke)
      ctx.lineWidth = lineWidth
      ctx.beginPath()
      ctx.moveTo(fx, fy)
      ctx.lineTo(tx, ty)
      ctx.stroke()
      ctx.globalAlpha = 1
      return
    }
    case 'text': {
      if (item.line === 'name' ? !atOrBelow(lod, 'frames') : lod !== 'full') return
      const px = fontPx(item.slot, zoom)
      if (px < frame.style.minTextPx) return
      const [boxX, top] = worldToScreen(view, item.x, item.top)
      const boxW = item.maxW * zoom
      const boxH = Math.max(item.slot * zoom, px * 1.4)
      if (!inViewport(boxX, top, boxW, boxH, width, height, 4)) return
      const sx = item.center ? boxX + boxW / 2 : boxX
      const ink = colorOf(theme, item.ink)
      const isOvalName = item.line === 'name' && item.owner !== null && p.ovalOwners.has(item.owner)
      const draw = (): void => {
        ctx.globalAlpha = alpha
        if (isOvalName) {
          const budget = boxW * OVAL_TEXT_BUDGET_RATIO
          const minPx = Math.max(frame.style.minTextPx, Math.floor(px * OVAL_MIN_FONT_RATIO))
          const raw = item.text ?? ''
          const fitted = fittedSize(p.measureText, px, raw, budget, item.bold, item.italic)
          const drawnPx = Math.max(minPx, fitted)
          const shown = drawnPx > fitted ? truncateText(p.measureText, drawnPx, raw, budget, item.bold, item.italic) : raw
          const sy = top + Math.max(0, (item.slot * zoom - drawnPx) / 2)
          text(p, shown, sx, sy, drawnPx, ink, { bold: item.bold, italic: item.italic, align: item.center ? 'center' : 'left', baseline: 'top' })
        } else {
          const sy = top + Math.max(0, (item.slot * zoom - px) / 2)
          label(p, item.text ?? '', sx, sy, px, ink,
            { bold: item.bold, italic: item.italic, align: item.center ? 'center' : 'left', budget: boxW })
        }
        ctx.globalAlpha = 1
      }
      if (p.deferred) p.deferred.push(draw)
      else draw()
      return
    }
    case 'no-data': {
      if (lod !== 'full') return
      const [sx, sy] = worldToScreen(view, item.right, item.y)
      const px = fontPx(item.size, zoom)
      const estW = estimateW(item.text, px) * 1.25
      if (!inViewport(sx - estW, sy, estW, px * 1.5, width, height, 4)) return
      ctx.globalAlpha = alpha
      label(p, item.text, sx, sy, px, colorOf(theme, item.ink), { align: 'right' })
      ctx.globalAlpha = 1
      return
    }
    case 'child-wash': {
      if (lod !== 'full') return
      const [sx, sy] = worldToScreen(view, item.rect.x, item.rect.y)
      const sw = item.rect.w * zoom
      const sh = item.rect.h * zoom
      if (!inViewport(sx, sy, sw, sh, width, height, 2)) return
      ctx.globalAlpha = alpha
      ctx.fillStyle = colorOf(theme, item.marker.wash)
      roundRect(ctx, sx, sy, sw, sh, cornerPx(frame.style.radius.rowWash, zoom))
      ctx.fill()
      ctx.fillStyle = colorOf(theme, item.marker.bar)
      ctx.fillRect(sx, sy, item.marker.barWidth * zoom, sh)
      ctx.globalAlpha = 1
      return
    }
    case 'port-link': {
      if (lod !== 'full') return
      const [fx, fy] = worldToScreen(view, item.behind[0], item.behind[1])
      const [tx, ty] = worldToScreen(view, item.tip[0], item.tip[1])
      if (!inViewport(Math.min(fx, tx), Math.min(fy, ty), Math.abs(tx - fx), Math.abs(ty - fy), width, height, 12)) return
      ctx.globalAlpha = alpha
      ctx.strokeStyle = colorOf(theme, item.stroke)
      ctx.lineWidth = frame.style.widths.portLink
      ctx.beginPath()
      ctx.moveTo(fx, fy)
      ctx.lineTo(tx, ty)
      ctx.stroke()
      if (fx !== tx || fy !== ty) arrowheadOpen(ctx, tx, ty, fx, fy, 10)
      ctx.globalAlpha = 1
      return
    }
    case 'port': {
      if (lod !== 'full') return
      const [sx, sy] = worldToScreen(view, item.rect.x, item.rect.y)
      const sw = item.rect.w * zoom
      const sh = item.rect.h * zoom
      if (!inViewport(sx, sy, sw, sh, width, height, item.strokeWidth + 2)) return
      ctx.globalAlpha = alpha
      box(p, sx, sy, sw, sh, cornerPx(frame.style.radius.port, zoom), colorOf(theme, item.fill), colorOf(theme, item.stroke),
        item.strokeWidth, false)
      label(p, item.text, sx + sw / 2, sy + sh / 2 - 5 * zoom, fontPx(frame.style.fonts.port, zoom), colorOf(theme, item.ink),
        { align: 'center', budget: sw - 6 * zoom })
      ctx.globalAlpha = 1
      return
    }
    default:
      return
  }
}

function paintEdge(p: Painter, edge: SceneFrame['edges'][number], bounds: WorldBounds | null): void {
  const { ctx, view, theme, frame, lod, dim, width, height } = p

  if (edge.kind === 'stroke') {
    if (lod === 'blocks') return
    if (bounds) {
      const [x0, y0] = worldToScreen(view, bounds.x0, bounds.y0)
      const [x1, y1] = worldToScreen(view, bounds.x1, bounds.y1)
      if (!inViewport(x0, y0, x1 - x0, y1 - y0, width, height, edge.width + 2)) return
    }
    ctx.globalAlpha = edge.dimmed ? dim : 1
    ctx.strokeStyle = colorOf(theme, edge.stroke)
    ctx.lineWidth = edge.width
    const points = decimateEdgePoints(frame, view.zoom, edge.points)
    ctx.lineJoin = 'miter'
    ctx.lineCap = 'butt'
    polyline(ctx, view, points)
    ctx.stroke()
    ctx.globalAlpha = 1
    return
  }
  if (edge.kind === 'head') {
    if (lod !== 'full') return
    const [tx, ty] = worldToScreen(view, edge.tip[0], edge.tip[1])
    const [bx, by] = worldToScreen(view, edge.behind[0], edge.behind[1])
    const len = 16 * view.zoom
    if (!inViewport(tx - len, ty - len, len * 2, len * 2, width, height, edge.width + 2)) return
    const alpha = edge.dimmed ? dim : 1
    ctx.strokeStyle = colorOf(theme, edge.stroke)
    ctx.lineWidth = edge.width
    if (edge.head === 'open') {
      ctx.globalAlpha = alpha
      arrowheadOpen(ctx, tx, ty, bx, by, len)
    } else {
      headPath(ctx, tx, ty, bx, by, len, edge.head !== 'triangle')
      ctx.globalAlpha = 1
      ctx.fillStyle = colorOf(theme, edge.fill)
      ctx.fill()
      ctx.globalAlpha = alpha
      ctx.stroke()
    }
    ctx.globalAlpha = 1
    return
  }
  if (lod === 'blocks') return
  if (bounds) {
    const [x0, y0] = worldToScreen(view, bounds.x0, bounds.y0)
    const [x1, y1] = worldToScreen(view, bounds.x1, bounds.y1)
    if (!inViewport(x0, y0, x1 - x0, y1 - y0, width, height, 2)) return
  }
  ctx.globalAlpha = edge.dimmed ? dim : 1
  ctx.fillStyle = colorOf(theme, edge.fill)
  ctx.strokeStyle = ctx.fillStyle
  ctx.lineWidth = 1
  polyline(ctx, view, edge.points)
  ctx.closePath()
  ctx.fill()
  ctx.stroke()
  ctx.globalAlpha = 1
}

function paintChrome(p: Painter, item: SceneFrame['chrome'][number]): void {
  const { ctx, theme, frame } = p

  switch (item.kind) {
    case 'popup': {
      box(p, item.rect.x, item.rect.y, item.rect.w, item.rect.h, 4,
        colorOf(theme, item.fill), colorOf(theme, item.border), 1, false)
      item.rows.forEach((row, index) => {
        label(p, row.text, item.rect.x + 8, item.rect.y + 8 + 20 * index,
          frame.style.fonts.chrome, colorOf(theme, row.ink))
      })
      return
    }
    default:
      return
  }
}

export function hitTest(frame: SceneFrame, world: readonly [number, number]): string | null {
  for (let index = frame.world.length - 1; index >= 0; index -= 1) {
    const item = frame.world[index]!
    const bounds = item.bounds
    if (!bounds) continue
    if (world[0] >= bounds.x && world[0] <= bounds.x + bounds.w && world[1] >= bounds.y && world[1] <= bounds.y + bounds.h) {
      if (item.kind === 'package' || item.kind === 'class' || item.kind === 'port') return item.id
    }
  }
  return null
}
