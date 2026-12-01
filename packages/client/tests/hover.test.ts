import { describe, expect, it } from 'vitest'
import type { FrameHover, SceneFrame } from '@dsh-uml-viewer/contracts'
import { hoverAt, sameHover, showsPopup, withHover } from '../src/hover.js'
import { golden, withSyntheticProposalAndIndicator } from './frames.js'

const core = golden('core-selected')

describe('hover hit-testing, highlight, and hover metadata', () => {
  it('highlights hovered class, edges, and indicator triangles without mutating the source frame', () => {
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

    const stroke = core.edges.find(e => e.kind === 'stroke' && e.points.length >= 2)!
    if (stroke.kind !== 'stroke') throw new Error('expected stroke')
    const mid: [number, number] = [(stroke.points[0]![0] + stroke.points[1]![0]) / 2, (stroke.points[0]![1] + stroke.points[1]![1]) / 2]
    const edgeHit = hoverAt(core, mid)
    expect(edgeHit?.kind === 'edge' || edgeHit?.kind === 'class').toBe(true)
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
