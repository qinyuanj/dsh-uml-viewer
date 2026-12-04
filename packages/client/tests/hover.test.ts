import { describe, expect, it } from 'vitest'
import type { FrameHover, SceneFrame } from '@dsh-uml-viewer/contracts'
import { hoverAt, sameHover, showsPopup, withHover } from '../src/hover.js'
import { golden, withSyntheticProposalAndIndicator } from './frames.js'

const core = golden('core-selected')

describe('hover hit-testing, highlight, and hover metadata', () => {
  it('highlights hovered class and edges, honors edge hit distance, and preserves unrelated geometry', () => {
    const cls = core.world.find(item => item.kind === 'class')!
    if (cls.kind !== 'class') throw new Error('expected class')
    const center: [number, number] = [cls.rect.x + cls.rect.w / 2, cls.rect.y + cls.rect.h / 2]
    const hit = hoverAt(core, center)
    expect(hit).toEqual({ kind: 'class', id: cls.id })
    expect(sameHover(hit, { kind: 'class', id: cls.id })).toBe(true)
    expect(sameHover(hit, null)).toBe(false)
    expect(withHover(core, null, null)).toBe(core)

    const highlighted = withHover(core, hit, center)
    expect(highlighted).not.toBe(core)
    expect(highlighted.world.find(item => item.kind === 'class' && item.id === cls.id && item.hovered)).toBeDefined()

    const base = golden('root')
    const stroke = base.edges.find(e => e.kind === 'stroke' && e.from === ':store' && e.to === ':serde')
    if (!stroke || stroke.kind !== 'stroke') throw new Error('expected store -> serde stroke')
    let best = 0
    for (let i = 1; i < stroke.points.length; i += 1) {
      const [a, b] = [stroke.points[i - 1]!, stroke.points[i]!]
      if (Math.hypot(b[0] - a[0], b[1] - a[1]) > Math.hypot(stroke.points[best + 1]![0] - stroke.points[best]![0], stroke.points[best + 1]![1] - stroke.points[best]![1])) best = i - 1
    }
    const [a, b] = [stroke.points[best]!, stroke.points[best + 1]!]
    const len = Math.hypot(b[0] - a[0], b[1] - a[1])
    const normal = [-(b[1] - a[1]) / len, (b[0] - a[0]) / len]
    const mid = [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2]
    const at = (d: number): [number, number] => [mid[0]! + normal[0]! * d, mid[1]! + normal[1]! * d]
    const edgeHit = { kind: 'edge' as const, from: ':store', to: ':serde' }
    expect(hoverAt(base, at(7.9))).toEqual(edgeHit)
    expect(hoverAt(base, at(-7.9))).toEqual(edgeHit)
    expect(hoverAt(base, at(8.2))).not.toEqual(edgeHit)
    expect(hoverAt(base, at(-8.2))).not.toEqual(edgeHit)

    const dimmed = core.edges.find(e => e.kind === 'stroke' && e.dimmed)
    if (!dimmed || dimmed.kind !== 'stroke') throw new Error('expected a dimmed relation')
    const hovered = withHover(core, { kind: 'edge', from: dimmed.from, to: dimmed.to }, null)
    const related = hovered.edges.filter(e => e.kind !== 'indicator' && e.from === dimmed.from && e.to === dimmed.to)
    expect(related.length).toBeGreaterThan(0)
    for (const edge of related) {
      if (edge.kind === 'indicator') continue
      expect([edge.stroke, edge.width, edge.hot, edge.warm, edge.dimmed])
        .toEqual([{ role: 'relation-hover' }, 1.6, true, false, false])
    }
  })

  it('uses producer hover metadata for bundled edge viaIds and dependency popup rows, and falls back when incomplete', () => {
    const base = withSyntheticProposalAndIndicator(core)
    const stroke = base.edges.find(e => e.kind === 'stroke' && e.points.length >= 2)!
    if (stroke.kind !== 'stroke') throw new Error('expected stroke')
    const hover: FrameHover = {
      complete: true,
      edges: [{ from: stroke.from, to: stroke.to, viaIds: [':core.order'],
        rows: [{ text: 'order -> repo (violation)', violating: true, ink: { role: 'violation' } }] }],
      indicators: [{ id: ':core.order', points: [[10, 10], [20, 15], [10, 20]],
        rows: [{ text: 'external dep', violating: true, ink: { role: 'violation' } }] }],
    }
    const frame: SceneFrame = { ...base, hover }
    const edgeHit = { kind: 'edge' as const, from: stroke.from, to: stroke.to }
    expect(showsPopup(frame, edgeHit)).toBe(true)
    const rendered = withHover(frame, edgeHit, [100, 100])
    expect(rendered.chrome.find(c => c.kind === 'popup')?.rows[0]?.text).toBe('order -> repo (violation)')

    const indHit = hoverAt(frame, [13, 15])
    expect(indHit).toMatchObject({ kind: 'indicator', id: ':core.order' })
    expect(withHover(frame, indHit, [13, 15]).chrome.find(c => c.kind === 'popup')?.rows[0]?.text).toBe('external dep')

    const incomplete: SceneFrame = { ...base, hover: { complete: false, edges: [], indicators: [] } }
    expect(showsPopup(incomplete, edgeHit)).toBe(false)
    expect(withHover(incomplete, edgeHit, [100, 100]).chrome).toEqual([])
  })
})
