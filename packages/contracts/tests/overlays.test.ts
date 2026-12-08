import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import {
  parsePanelAction, parseResidentLine, RESIDENT_LINE_MAX_BYTES, SOURCE_LIMITS, utf8Bytes,
  validateCardModel, validateSourceModel,
} from '../src/index.js'

const card = {
  id: ':core.order', title: 'order', contentHeight: 342, viewHeight: 120, scroll: 192, maxScroll: 222,
  items: [{
    kind: 'stats', y: 116, h: 18, text: 'order', color: { role: 'ink' }, titleFont: false, x: 30, clipRight: 242,
    cells: [{ id: 'crap', text: '4.0μ', left: 252, right: 308, center: false, color: { role: 'quality-stroke', grade: 10 }, tip: null }],
    bars: [{ id: 'kill', left: 414, right: 624, fraction: 0.58, color: { role: 'quality-stroke', grade: 1 } }],
    stripe: true, swatch: { role: 'quality-stroke', grade: 5.5 }, clickable: true, module: false, opName: 'place', rel: null,
  }],
}

const source = {
  file: 'D:/project/src/order.rs', title: 'src/order.rs:1', line: 1, lang: 'rust',
  text: '\tpub fn place()\n\tself.id',
}

describe('overlay validators', () => {
  it('validates real resident card/source protocol samples and synthetic models', () => {
    const [detail, opened] = ['card', 'source'].map(name =>
      parseResidentLine(readFileSync(new URL(`./protocol-samples/${name}.json`, import.meta.url), 'utf8').trimEnd()))
    expect(detail?.event === 'card' && detail.card?.id).toBe(':catalog')
    expect(opened?.event === 'source' && opened.source.line).toBe(82)
    expect(opened?.event === 'source' && opened.source.text.split('\n')[81]).toContain('export function target()')
    expect(validateCardModel(card)).toEqual(card)
    expect(validateSourceModel(source)).toEqual(source)
    expect(validateSourceModel({ ...source, line: null, text: '' })).toEqual({ ...source, line: null, text: '' })
    expect(parseResidentLine(JSON.stringify({ version: 1, seq: 8, event: 'card', card: null }))).toEqual({ version: 1, seq: 8, event: 'card', card: null })
    expect(parseResidentLine(JSON.stringify({ version: 1, seq: 7, event: 'inspector', inspector: {} }))).toBeNull()
    expect(RESIDENT_LINE_MAX_BYTES).toBe(16_777_216)
    expect(Object.isFrozen(SOURCE_LIMITS)).toBe(true)
    expect(SOURCE_LIMITS).toEqual({
      maxFileBytes: 4 * 1024 * 1024,
      maxRows: 200_000,
      maxEventBytes: 8 * 1024 * 1024,
      maxPathBytes: 4096,
      maxLangBytes: 64,
    })
    for (const t of ['', 'ascii', 'é', '中文', '😀x', 'a\uD800b']) expect(utf8Bytes(t)).toBe(new TextEncoder().encode(t).length)
  })

  it('enforces source invariants, bounds, and overlay panel actions', () => {
    for (const [bad, err] of [
      [{ ...source, line: 3 }, /source\.line/],
      [{ ...source, line: 0 }, /source\.line/],
      [{ ...source, line: 1.5 }, /source\.line/],
      [{ ...source, line: null, text: '\n'.repeat(SOURCE_LIMITS.maxRows) }, /exceeds 200000 lines/],
      [{ ...source, line: null, text: 'a'.repeat(SOURCE_LIMITS.maxFileBytes + 1) }, /exceeds 4194304/],
      [{ ...source, text: 42 }, /source\.text/],
      [{ ...source, file: 'f'.repeat(4097) }, /source\.file/],
      [{ ...source, title: 't'.repeat(4097) }, /source\.title/],
      [{ ...source, lang: 'l'.repeat(65) }, /source\.lang/],
    ] as const) expect(() => validateSourceModel(bad)).toThrow(err)
    expect(() => validateCardModel({ ...card, maxScroll: Number.NaN })).toThrow(/maxScroll/)
    expect(parsePanelAction({ action: 'open-card', at: [10, 20] })).toEqual({ action: 'open-card', at: [10, 20] })
    expect(parsePanelAction({ action: 'open-source', id: ':core.order', member: 'place' })).toEqual({ action: 'open-source', id: ':core.order', member: 'place' })
    expect(() => parsePanelAction({ action: 'open-card' })).toThrow(/open-card needs an id or a point/)
  })
})
