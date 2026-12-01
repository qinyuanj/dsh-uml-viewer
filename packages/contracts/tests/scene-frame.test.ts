import { readFileSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'
import { KNOWN_WORLD_KINDS, validateSceneFrame } from '../src/index.js'
import type { SceneFrame } from '../src/index.js'

const frames = path.resolve(fileURLToPath(new URL('../../../crates/frame/tests/fixtures/frames', import.meta.url)))
const GOLDEN_FILES = ['core-selected.frame.json', 'root-hover-frames.frame.json', 'root.frame.json'] as const
const golden = (name: string): unknown => JSON.parse(readFileSync(path.join(frames, name), 'utf8'))

describe('scene frame validation', () => {
  it('accepts every producer golden unchanged, including dry summary and hover popup', () => {
    const withDry = { ...(golden('root.frame.json') as Record<string, unknown>), dry: {
      candidates: 1, attributed: 1, unattributed: 0, clusters: 1, shownClusters: 1, truncated: false, weakest: 0.8,
      clusterList: [{ members: [{ file: 'src/a.rs', startLine: 1, endLine: 5, name: 'f1' }], classes: [':scene.a'], weakest: 0.8 }],
    } }
    expect(validateSceneFrame(withDry).dry?.clusterList[0]?.classes).toEqual([':scene.a'])
    const kinds = new Set<string>()
    for (const name of GOLDEN_FILES) {
      const value = golden(name)
      const parsed = validateSceneFrame(value)
      expect(parsed, name).toEqual(value as SceneFrame)
      for (const item of parsed.world) kinds.add(item.kind)
    }
    for (const kind of kinds) expect(KNOWN_WORLD_KINDS.has(kind), kind).toBe(true)
    expect([...kinds].sort()).toEqual(['band', 'class', 'level', 'marker', 'no-data', 'package', 'port', 'port-link', 'quality', 'rule', 'text'])
    expect(validateSceneFrame(golden('root-hover-frames.frame.json')).chrome.map(i => i.kind)).toEqual(['popup'])
    const selected = validateSceneFrame(golden('core-selected.frame.json'))
    expect(new Set(selected.edges.filter(e => e.kind === 'head').map(e => e.head)))
      .toEqual(new Set(['open', 'triangle', 'diamond', 'diamond-fill']))
  })

  it('validates legend row ids and rejects legacy chrome kinds', () => {
    const zh = validateSceneFrame(golden('root.frame.json'))
    const ids = zh.legend.sections.flatMap(s => s.rows.map(r => r.id))
    expect(ids).toContain('dependency-chain')
    const noData = zh.legend.sections.flatMap(s => s.rows).find(r => r.id === 'no-data')!.label
    expect(noData).toMatch(/[\u3400-\u9fff]/)
    for (const kind of ['title', 'proposal-banner', 'back', 'status', 'hint']) {
      expect(() => validateSceneFrame({ ...(golden('root.frame.json') as Record<string, unknown>),
        chrome: [{ kind, text: 'x', at: [12, 8], ink: { role: 'muted' } }] })).toThrow(/unknown chrome kind/)
    }
  })

  it.each([
    ['schema', (f: Record<string, unknown>) => { f.schema = 'other' }, /schema/],
    ['version', (f: Record<string, unknown>) => { f.version = 2 }, /version/],
    ['missing world', (f: Record<string, unknown>) => { delete f.world }, /world/],
    ['bad lod', (f: Record<string, unknown>) => { (f.world as Record<string, unknown>[])[0]!.lod = 'huge' }, /lod/],
    ['color without role', (f: Record<string, unknown>) => { (f.world as Record<string, unknown>[])[0]!.stroke = { grade: 3 } }, /role/],
    ['bad viewport', (f: Record<string, unknown>) => { f.viewport = { width: '1', height: 2 } }, /viewport/],
    ['bad camera', (f: Record<string, unknown>) => { f.camera = { x: 0, y: 0 } }, /camera/],
    ['bad style', (f: Record<string, unknown>) => { f.style = {} }, /style/],
    ['bad grade', (f: Record<string, unknown>) => { ((f.world as Record<string, unknown>[]).find(v => v.kind === 'quality')!).fill = { role: 'quality-fill', grade: 'x' } }, /grade/],
    ['bad head', (f: Record<string, unknown>) => { ((f.edges as Record<string, unknown>[]).find(v => v.kind === 'head')!).head = 'arrow' }, /head/],
    ['bad legend', (f: Record<string, unknown>) => { f.legend = {} }, /legend\.sections/],
    ['legend row missing label', (f: Record<string, unknown>) => { delete (f.legend as { sections: { rows: Record<string, unknown>[] }[] }).sections[0]!.rows[0]!.label }, /label/],
  ])('rejects invalid %s', (_name, mutate, err) => {
    const frame = golden('core-selected.frame.json') as Record<string, unknown>
    mutate(frame)
    expect(() => validateSceneFrame(frame)).toThrow(err)
  })

  it('keeps additive world kinds, validates waiting frames, and caches validated references', () => {
    const raw = golden('root.frame.json') as Record<string, unknown>
    ;(raw.world as Record<string, unknown>[]).push({ kind: 'future-item', lod: 'full', bounds: null, dimmed: false, ink: { role: 'future-role' } })
    const parsed = validateSceneFrame(raw)
    expect(parsed.world.at(-1)?.kind).toBe('future-item')
    expect(validateSceneFrame(parsed)).toBe(parsed)
    expect(validateSceneFrame({
      schema: 'dsh-uml-viewer/scene-frame', version: 1, viewport: { width: 800, height: 600 },
      camera: { x: 0, y: 0, zoom: 1 }, lod: 'blocks', waiting: true,
      style: parsed.style, world: [], edges: [], chrome: [], legend: { sections: [] },
    }).waiting).toBe(true)
  })
})
