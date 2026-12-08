import { readFileSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'
import {
  RESIDENT_SCHEMA, RESIDENT_VERSION, SESSION_STATE_SCHEMA, parseResidentLine, residentAction,
  validateResidentEvent, validateSessionState,
} from '../src/index.js'

const frames = path.resolve(fileURLToPath(new URL('../../../crates/frame/tests/fixtures/frames', import.meta.url)))
const GOLDEN_FILES = ['core-selected.frame.json', 'root-hover-frames.frame.json', 'root.frame.json'] as const
const golden = (name: string): unknown => JSON.parse(readFileSync(path.join(frames, name), 'utf8'))

const baseState = {
  schema: SESSION_STATE_SCHEMA, version: 1, diagram: 'D:/project/diagram.edn', context: null,
  focus: [], proposalId: null, openLayer: null, declutter: null,
  camera: { x: 0, y: 0, zoom: 1 }, selected: null, detail: null,
}

describe('resident protocol', () => {
  it('accepts frame events wrapping every kept golden and standard resident lines', () => {
    for (const name of GOLDEN_FILES) {
      const data = golden(name)
      const event = parseResidentLine(JSON.stringify({ version: 1, seq: 3, event: 'frame', frame: data }))
      expect(event?.event === 'frame' && event.frame).toEqual(data)
    }
    const lines = [
      { version: 1, seq: null, event: 'ready', schema: RESIDENT_SCHEMA, frameSchema: 'dsh-uml-viewer/scene-frame',
        frameVersion: 1, stateSchema: SESSION_STATE_SCHEMA, stateVersion: 1, actions: ['open', 'display', 'quit'] },
      { version: 1, seq: 4, event: 'ack' },
      { version: 1, seq: 5, event: 'error', message: 'unknown action' },
      { version: 1, seq: 6, event: 'search', query: 'graph', results: [{ id: ':ir.graph', name: 'Graph', ns: 'ir', label: 'ir' }] },
      { version: 1, seq: 7, event: 'context', context: { kind: 'proposal', proposalId: ':p-shop', name: 'P', edn: '{:context :proposal}' } },
      { version: 1, seq: 8, event: 'state', state: { ...baseState, loadedDiagram: { version: 1, sha256: 'a'.repeat(64) } },
        breadcrumbs: [{ id: null, name: 'Shop' }, { id: ':core', name: 'core' }],
        status: { code: 'missing-file', path: 'D:/project/diagram.edn' }, proposals: [{ id: ':p-shop', name: 'Shop split' }] },
      { version: 1, seq: 9, event: 'quality-target', target: { id: ':core', kind: 'component', files: ['src/core/a.rs'] } },
    ]
    for (const line of lines) expect(parseResidentLine(JSON.stringify(line))).toEqual(line)
    expect(validateResidentEvent({ version: 1, seq: 10, event: 'state', state: baseState }))
      .toEqual({ version: 1, seq: 10, event: 'state', state: baseState, breadcrumbs: [], status: null, proposals: [] })
  })

  it.each([
    ['version', { version: 2, seq: 1, event: 'ack' }, /version/],
    ['missing event', { version: 1, seq: 1 }, /event/],
    ['bad frame', { version: 1, seq: 1, event: 'frame', frame: { version: 2 } }, /schema/],
    ['bad error', { version: 1, seq: 1, event: 'error', message: 7 }, /message/],
    ['bad state schema', { version: 1, seq: 1, event: 'state', state: { ...baseState, schema: 'x' } }, /schema/],
    ['bad breadcrumbs', { version: 1, seq: 1, event: 'state', state: baseState, breadcrumbs: [{ id: null, name: '' }] }, /breadcrumbs/],
    ['bad status', { version: 1, seq: 1, event: 'state', state: baseState, status: { code: 'lost' } }, /status/],
    ['bad proposals', { version: 1, seq: 1, event: 'state', state: baseState, proposals: [{ id: ':p', name: '' }] }, /proposals/],
    ['bad target', { version: 1, seq: 1, event: 'quality-target', target: { id: ':core', kind: 'component', files: [] } }, /target/],
    ['bad search', { version: 1, seq: 1, event: 'search', query: 'a', results: {} }, /results/],
  ])('rejects invalid %s', (_label, line, message) => {
    expect(() => validateResidentEvent(line)).toThrow(message)
  })

  it('validates session state fingerprints, ignores additive events, and serializes actions', () => {
    expect(validateSessionState({ ...baseState, loadedDiagram: null }).loadedDiagram).toBeNull()
    expect(() => validateSessionState({ ...baseState, loadedDiagram: { version: 1, sha256: 'bad' } })).toThrow(/loadedDiagram/)
    expect(() => validateSessionState({ ...baseState, focus: ':core' })).toThrow(/focus/)
    expect(parseResidentLine(JSON.stringify({ version: 1, seq: 9, event: 'inspector', extra: {} }))).toBeNull()
    expect(() => parseResidentLine('not json')).toThrow(/JSON/)
    expect(residentAction({ action: 'display', path: 'diagram.edn' }, 9))
      .toBe(`{"version":${RESIDENT_VERSION},"seq":9,"action":"display","path":"diagram.edn"}`)
  })
})
