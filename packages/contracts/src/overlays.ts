import type { FrameColor } from './scene-frame.js'
import { at, bool, boundedList, boundedStr, color, list, num, optNum, optStr, record, str, utf8Bytes } from './validate.js'

export { utf8Bytes }

export interface CardCell {
  id: string; text: string; left: number; right: number; center: boolean; color: FrameColor; tip: string | null
}
export interface CardBar { id: string; left: number; right: number; fraction: number; color: FrameColor }
export interface CardItem {
  kind: string; y: number; h: number; text: string | null; color: FrameColor; titleFont: boolean
  x: number; clipRight: number | null; cells: CardCell[]; bars: CardBar[]; stripe: boolean
  swatch: FrameColor | null; clickable: boolean; module: boolean; opName: string | null; rel: string | null
}
export interface CardModel {
  id: string; title: string; contentHeight: number; viewHeight: number; scroll: number; maxScroll: number; items: CardItem[]
}
export interface SourceToken { text: string; kind: string }
export interface SourceRow { number: number; text: string; display: string; marked: boolean; tokens: SourceToken[] }
export interface SourceModel { file: string; title: string; line: number | null; lang: string; rows: SourceRow[] }

export const SOURCE_LIMITS = Object.freeze({
  maxFileBytes: 256 * 1024,
  maxRows: 4000,
  maxLineBytes: 4096,
  maxDisplayBytes: 8192,
  maxRunsPerRow: 512,
  maxRuns: 20_000,
  maxEventBytes: 2 * 1024 * 1024,
  maxPathBytes: 4096,
  maxLangBytes: 64,
})

export const RESIDENT_LINE_MAX_BYTES = 16 * 1024 * 1024

function cardItem(value: unknown, label: string): CardItem {
  const s = record(value, label)
  return {
    kind: str(s.kind, `${label}.kind`), y: num(s.y, `${label}.y`), h: num(s.h, `${label}.h`),
    text: optStr(s.text, `${label}.text`), color: color(s.color, `${label}.color`),
    titleFont: bool(s.titleFont, `${label}.titleFont`), x: num(s.x, `${label}.x`),
    clipRight: optNum(s.clipRight, `${label}.clipRight`),
    cells: list(s.cells, `${label}.cells`).map((entry, i) => {
      const w = `${label}.cells[${i}]`, c = record(entry, w)
      return { id: str(c.id, `${w}.id`), text: str(c.text, `${w}.text`), left: num(c.left, `${w}.left`),
        right: num(c.right, `${w}.right`), center: bool(c.center, `${w}.center`),
        color: color(c.color, `${w}.color`), tip: optStr(c.tip, `${w}.tip`) }
    }),
    bars: list(s.bars, `${label}.bars`).map((entry, i) => {
      const w = `${label}.bars[${i}]`, b = record(entry, w)
      return { id: str(b.id, `${w}.id`), left: num(b.left, `${w}.left`), right: num(b.right, `${w}.right`),
        fraction: num(b.fraction, `${w}.fraction`), color: color(b.color, `${w}.color`) }
    }),
    stripe: bool(s.stripe, `${label}.stripe`),
    swatch: s.swatch === null || s.swatch === undefined ? null : color(s.swatch, `${label}.swatch`),
    clickable: bool(s.clickable, `${label}.clickable`), module: bool(s.module, `${label}.module`),
    opName: optStr(s.opName, `${label}.opName`), rel: optStr(s.rel, `${label}.rel`),
  }
}

export function validateCardModel(value: unknown, label = 'card'): CardModel {
  const s = record(value, label)
  return {
    id: str(s.id, `${label}.id`), title: str(s.title, `${label}.title`),
    contentHeight: num(s.contentHeight, `${label}.contentHeight`), viewHeight: num(s.viewHeight, `${label}.viewHeight`),
    scroll: num(s.scroll, `${label}.scroll`), maxScroll: num(s.maxScroll, `${label}.maxScroll`),
    items: list(s.items, `${label}.items`).map((item, i) => cardItem(item, `${label}.items[${i}]`)),
  }
}

const TOKEN_KINDS = new Set(['keyword', 'string', 'comment', 'ink'])

export function validateSourceModel(value: unknown, label = 'source'): SourceModel {
  const source = record(value, label)
  const line = optNum(source.line, `${label}.line`)
  const items = boundedList(source.rows, `${label}.rows`, SOURCE_LIMITS.maxRows)
  if (line !== null && (!Number.isInteger(line) || line < 1 || line > items.length)) {
    at(`${label}.line`, `must be null or a row number from 1 to ${items.length}`)
  }
  let runs = 0
  const rows = items.map((row, index): SourceRow => {
    const where = `${label}.rows[${index}]`, item = record(row, where)
    const number = num(item.number, `${where}.number`)
    if (number !== index + 1) at(`${where}.number`, `must be ${index + 1}`)
    const display = boundedStr(item.display, `${where}.display`, SOURCE_LIMITS.maxDisplayBytes)
    const marked = bool(item.marked, `${where}.marked`)
    if (marked !== (number === line)) at(`${where}.marked`, 'must mark exactly the declaration line')
    const tokenItems = boundedList(item.tokens, `${where}.tokens`, SOURCE_LIMITS.maxRunsPerRow)
    runs += tokenItems.length
    if (runs > SOURCE_LIMITS.maxRuns) at(`${label}.rows`, `exceed ${SOURCE_LIMITS.maxRuns} token runs`)
    const tokens = tokenItems.map((token, ti) => {
      const tw = `${where}.tokens[${ti}]`, run = record(token, tw)
      const kind = str(run.kind, `${tw}.kind`)
      if (!TOKEN_KINDS.has(kind)) at(`${tw}.kind`, `unknown token kind ${JSON.stringify(kind)}`)
      return { text: str(run.text, `${tw}.text`), kind }
    })
    if (tokens.map(run => run.text).join('') !== display) at(`${where}.tokens`, 'must join to the display text')
    return { number, text: boundedStr(item.text, `${where}.text`, SOURCE_LIMITS.maxLineBytes), display, marked, tokens }
  })
  return {
    file: boundedStr(source.file, `${label}.file`, SOURCE_LIMITS.maxPathBytes),
    title: boundedStr(source.title, `${label}.title`, SOURCE_LIMITS.maxPathBytes),
    line, lang: boundedStr(source.lang, `${label}.lang`, SOURCE_LIMITS.maxLangBytes), rows,
  }
}
