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
  rows: [
    { number: 1, text: '\tpub fn place()', display: '  pub fn place()', marked: true,
      tokens: [{ text: '  ', kind: 'ink' }, { text: 'pub', kind: 'keyword' }, { text: ' fn place()', kind: 'ink' }] },
    { number: 2, text: '\tself.id', display: '  self.id', marked: false,
      tokens: [{ text: '  ', kind: 'ink' }, { text: 'self.id', kind: 'ink' }] },
  ],
}

describe('overlay validators', () => {
  it('validates real resident card/source protocol samples and synthetic models', () => {
    const [detail, opened] = ['card', 'source'].map(name =>
      parseResidentLine(readFileSync(new URL(`./protocol-samples/${name}.json`, import.meta.url), 'utf8').trimEnd()))
    expect(detail?.event === 'card' && detail.card?.id).toBe(':catalog')
    expect(opened?.event === 'source' && opened.source.rows.filter(r => r.marked).map(r => r.number)).toEqual([82])
    expect(validateCardModel(card)).toEqual(card)
    expect(validateSourceModel(source)).toEqual(source)
    expect(parseResidentLine(JSON.stringify({ version: 1, seq: 8, event: 'card', card: null }))).toEqual({ version: 1, seq: 8, event: 'card', card: null })
    expect(parseResidentLine(JSON.stringify({ version: 1, seq: 7, event: 'inspector', inspector: {} }))).toBeNull()
    expect(RESIDENT_LINE_MAX_BYTES).toBe(16_777_216)
    expect(Object.isFrozen(SOURCE_LIMITS)).toBe(true)
    for (const t of ['', 'ascii', 'é', '中文', '😀x', 'a\uD800b']) expect(utf8Bytes(t)).toBe(new TextEncoder().encode(t).length)
  })

  it('enforces source row invariants, bounds, and overlay panel actions', () => {
    const row = (n: number, text = 'x') => ({ number: n, text, display: text, marked: false, tokens: text ? [{ text, kind: 'ink' }] : [] })
    const long = 'é'.repeat(SOURCE_LIMITS.maxLineBytes / 2)
    const punct = ';'.repeat(SOURCE_LIMITS.maxRunsPerRow + 1)
    for (const [bad, err] of [
      [{ ...source, line: 3 }, /source\.line/],
      [{ ...source, rows: [source.rows[0], { ...source.rows[1], number: 3 }] }, /rows\[1\]\.number/],
      [{ ...source, rows: source.rows.map(r => ({ ...r, marked: true })) }, /rows\[1\]\.marked/],
      [{ ...source, rows: [{ ...source.rows[0], tokens: [] }, source.rows[1]] }, /must join/],
      [{ ...source, rows: [{ ...source.rows[0], tokens: [{ text: source.rows[0]!.display, kind: 'bold' }] }, source.rows[1]] }, /kind/],
      [{ ...source, line: null, rows: Array.from({ length: SOURCE_LIMITS.maxRows + 1 }, (_, i) => row(i + 1, '')) }, /limit is 4000/],
      [{ ...source, line: null, rows: [{ ...row(1, long), text: `${long}x` }] }, /exceeds 4096/],
      [{ ...source, line: null, rows: [{ ...row(1, punct), tokens: [...punct].map(t => ({ text: t, kind: 'ink' })) }] }, /513 items/],
      [{ ...source, file: 'f'.repeat(4097) }, /source\.file/],
    ] as const) expect(() => validateSourceModel(bad)).toThrow(err)
    expect(() => validateCardModel({ ...card, maxScroll: Number.NaN })).toThrow(/maxScroll/)
    expect(parsePanelAction({ action: 'open-card', at: [10, 20] })).toEqual({ action: 'open-card', at: [10, 20] })
    expect(parsePanelAction({ action: 'open-source', id: ':core.order', member: 'place' })).toEqual({ action: 'open-source', id: ':core.order', member: 'place' })
    expect(() => parsePanelAction({ action: 'open-card' })).toThrow(/open-card needs an id or a point/)
  })
})
