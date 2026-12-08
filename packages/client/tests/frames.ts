import { readFileSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import type { SceneFrame } from '@dsh-uml-viewer/contracts'

const framesDir = path.resolve(fileURLToPath(new URL('../../../crates/frame/tests/fixtures/frames', import.meta.url)))

export const KEPT_FRAMES = ['root', 'core-selected', 'root-hover-frames'] as const
export type KeptFrameName = typeof KEPT_FRAMES[number]

export function golden(name: KeptFrameName): SceneFrame {
  return JSON.parse(readFileSync(path.join(framesDir, `${name}.frame.json`), 'utf8')) as SceneFrame
}

export function withSyntheticProposalAndIndicator(base: SceneFrame = golden('root')): SceneFrame {
  return {
    ...base,
    world: [
      ...base.world,
      {
        kind: 'package', lod: 'blocks', bounds: { x: 0, y: 0, w: 300, h: 200 }, dimmed: false,
        id: ':proposal.domain', rect: { x: 0, y: 0, w: 300, h: 200 }, text: 'Domain', band: 'green',
        size: 16, maxW: 260, missing: false, missingCount: null,
        fill: { role: 'quality-fill', grade: 9 }, stroke: { role: 'quality-stroke', grade: 9 },
        strokeWidth: 2, ink: { role: 'ink' }, grade: 9, selected: false, related: false,
      },
    ],
    edges: [
      ...base.edges,
      {
        kind: 'indicator', lod: 'blocks', id: ':core.order', points: [[10, 10], [20, 15], [10, 20]],
        violating: true, fill: { role: 'violation' }, dimmed: false,
      },
    ],
  }
}
