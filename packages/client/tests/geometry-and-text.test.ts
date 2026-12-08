import { fileURLToPath } from 'node:url'
import { describe, expect, it, vi } from 'vitest'
import {
  boundsOfPoints, cornerPx, cssToWorld, estimateW, fittedSize, fontPx, inViewport, measureFor,
  rectVisible, resetMeasureCache, screenToWorld, textWidth16, truncateText, viewTransform, worldToScreen,
} from '../src/fit.js'
import { FONT_FAMILY, loadSarasa } from '../src/font.js'
import { clampDockWidth, DOCK_WIDTH, layoutFor } from '../src/layout.js'
import { ENGLISH_TEXT, panelText } from '../src/locale.js'
import { readFontMetrics } from './font-metrics.js'
import { recordingContext } from './fakes.js'
import { golden } from './frames.js'

const fontPath = fileURLToPath(new URL('../../../fonts/SarasaMonoSC-Regular.ttf', import.meta.url))

describe('geometry, measurement, layout, font, and locale', () => {
  it('computes transforms, pointer mapping, culling, and text fitting accurately', () => {
    const frame = golden('root')
    const view = viewTransform(frame, 800, 600)
    const [sx, sy] = worldToScreen(view, 42, -17)
    const [wx, wy] = screenToWorld(view, sx, sy)
    expect(wx).toBeCloseTo(42, 6)
    expect(wy).toBeCloseTo(-17, 6)
    expect(cssToWorld(frame, { width: 800, height: 600 }, 400, 300)).not.toBeNull()
    expect(boundsOfPoints([[1, 2], [5, -3]])).toEqual({ x0: 1, y0: -3, x1: 5, y1: 2 })
    expect(inViewport(10, 10, 50, 50, 800, 600)).toBe(true)
    expect(rectVisible(view, 100, 50)).toBe(true)
    expect(fontPx(16, 0.5)).toBe(8)
    expect(cornerPx(8, 0.1)).toBe(0)
    expect(cornerPx(8, 1)).toBe(8)

    expect(textWidth16('中文')).toBeGreaterThan(textWidth16('ab'))
    expect(estimateW('hello', 16)).toBeGreaterThan(0)
    const est = (size: number, text: string) => estimateW(text, size)
    expect(fittedSize(est, 16, 'very long identifier name', 40, false, false)).toBeLessThan(16)
    expect(truncateText(est, 16, 'abcdefghij', 30, false, false)).toMatch(/…$/)

    const ctx = recordingContext()
    const m = measureFor(ctx as unknown as CanvasRenderingContext2D)
    expect(m.measure(16, 'abc')).toBe(m.measure(16, 'abc'))
    resetMeasureCache()
    expect(measureFor(ctx as unknown as CanvasRenderingContext2D)).not.toBe(m)

    const metrics = readFontMetrics(fontPath, FONT_FAMILY)
    expect(metrics.advancePx('中'.codePointAt(0)!, 16)).toBeGreaterThan(metrics.advancePx('a'.codePointAt(0)!, 16))
  })

  it('clamps dock layout, loads Sarasa once, and resolves localized text', async () => {
    expect(layoutFor(DOCK_WIDTH - 1)).toBe('drawer')
    expect(layoutFor(DOCK_WIDTH)).toBe('docked')
    expect(clampDockWidth(1000, 100)).toBe(320)
    expect(clampDockWidth(1000, 900)).toBe(760)

    expect(ENGLISH_TEXT.t('legend.title')).toBeTruthy()
    expect(panelText(() => undefined).t('actionBar.label')).toBe(ENGLISH_TEXT.t('actionBar.label'))

    const load = vi.fn(async () => undefined)
    const add = vi.fn()
    vi.stubGlobal('FontFace', vi.fn(function (this: Record<string, unknown>, family: string) { this.family = family; this.load = load }))
    vi.stubGlobal('document', { fonts: { add } })
    await loadSarasa()
    await loadSarasa()
    expect(FONT_FAMILY).toBe('UML Viewer Sarasa')
    expect(load).toHaveBeenCalledTimes(1)
    vi.unstubAllGlobals()
  })
})
