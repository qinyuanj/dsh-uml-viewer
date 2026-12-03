import { describe, expect, it } from 'vitest'
import { FONT_STACK, hitTest, paintFrame, tierOf } from '../src/paint.js'
import { DARK_TOKENS, fakeCanvas, LIGHT_TOKENS } from './fakes.js'
import { golden, KEPT_FRAMES, withSyntheticProposalAndIndicator } from './frames.js'

describe('canvas painter, primitives and edges', () => {
  it('paints all kept golden frames cleanly across light and dark themes with DPR scaling', () => {
    for (const name of KEPT_FRAMES) {
      const frame = golden(name)
      const canvas = fakeCanvas({ tokens: LIGHT_TOKENS, dpr: 2, width: frame.viewport.width, height: frame.viewport.height })
      paintFrame(frame, canvas)
      expect(canvas.width).toBe(Math.round(frame.viewport.width * 2))
      expect(canvas.height).toBe(Math.round(frame.viewport.height * 2))
      const ops = canvas.recording.ops
      expect(ops[0]!.op).toBe('setTransform')
      expect(ops.some(op => op.op === 'fillRect' && op.fillStyle === LIGHT_TOKENS['--dsw-alias-bg-base'])).toBe(true)
      expect(ops.some(op => op.op === 'fillText' && op.font?.includes(FONT_STACK))).toBe(true)

      const dark = fakeCanvas({ tokens: DARK_TOKENS, dark: true, width: frame.viewport.width, height: frame.viewport.height })
      paintFrame(frame, dark)
      expect(dark.recording.ops.some(op => op.op === 'fillRect' && op.fillStyle === DARK_TOKENS['--dsw-alias-bg-base'])).toBe(true)
    }
  })

  it('paints class boxes, ports, quality badges, edges, arrowheads, indicators, popups, and waiting canvas', () => {
    const core = golden('core-selected')
    expect(tierOf(core)).toBe('full')
    const canvas = fakeCanvas({ tokens: DARK_TOKENS, dark: true })
    paintFrame(core, canvas)
    const ops = canvas.recording.ops
    expect(ops.some(op => op.op === 'arc')).toBe(true)
    expect(ops.some(op => op.op === 'stroke' && (op.lineWidth ?? 0) > 0)).toBe(true)
    expect(ops.some(op => op.op === 'fillText')).toBe(true)

    const hCanvas = fakeCanvas({ tokens: LIGHT_TOKENS })
    paintFrame(golden('root-hover-frames'), hCanvas)
    expect(hCanvas.recording.ops.some(op => op.op === 'fillText')).toBe(true)

    const iCanvas = fakeCanvas({ tokens: LIGHT_TOKENS })
    paintFrame(withSyntheticProposalAndIndicator(core), iCanvas)
    expect(iCanvas.recording.ops.some(op => op.op === 'closePath')).toBe(true)

    const waiting = fakeCanvas({ tokens: LIGHT_TOKENS })
    paintFrame({ ...core, waiting: true, world: [], edges: [], chrome: [] }, waiting)
    expect(waiting.recording.ops.filter(op => op.op === 'fillText')).toEqual([])
  })

  it('respects LOD filtering and hit-tests visible classes and packages', () => {
    const root = golden('root')
    const lowZoom = { ...root, camera: { ...root.camera, zoom: 0.05 } }
    expect(tierOf(lowZoom)).toBe('blocks')
    const canvas = fakeCanvas({ tokens: LIGHT_TOKENS })
    paintFrame(lowZoom, canvas)
    expect(canvas.recording.ops.length).toBeGreaterThan(2)

    const box = root.world.find(item => item.kind === 'class')!
    if (box.kind !== 'class') throw new Error('expected class')
    expect(hitTest(root, [box.rect.x + box.rect.w / 2, box.rect.y + box.rect.h / 2])).toBe(box.id)
    expect(hitTest(root, [-99999, -99999])).toBeNull()
  })
})
