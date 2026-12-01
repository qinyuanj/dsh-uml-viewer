import type { FrameColor, FramePoint, FrameRect } from './scene-frame.js'
import type { DiscussionContext, SearchResult } from './resident.js'

export function at(label: string, message: string): never {
  throw new Error(`${label}: ${message}`)
}

export function record(value: unknown, label: string): Record<string, unknown> {
  if (!value || typeof value !== 'object' || Array.isArray(value)) at(label, 'must be an object')
  return value as Record<string, unknown>
}

export function str(value: unknown, label: string): string {
  if (typeof value !== 'string') at(label, 'must be a string')
  return value
}

export function num(value: unknown, label: string): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) at(label, 'must be a finite number')
  return value
}

export function bool(value: unknown, label: string): boolean {
  if (typeof value !== 'boolean') at(label, 'must be a boolean')
  return value
}

export function list(value: unknown, label: string): unknown[] {
  if (!Array.isArray(value)) at(label, 'must be an array')
  return value
}

export const optStr = (value: unknown, label: string): string | null =>
  value === null || value === undefined ? null : str(value, label)

export const optNum = (value: unknown, label: string): number | null =>
  value === null || value === undefined ? null : num(value, label)

export function oneOf<T extends string>(value: unknown, allowed: readonly T[], label: string): T {
  if (typeof value !== 'string' || !(allowed as readonly string[]).includes(value)) {
    at(label, `must be one of ${allowed.join(', ')}`)
  }
  return value as T
}

export function utf8Bytes(text: string): number {
  let bytes = 0
  for (let i = 0; i < text.length; i += 1) {
    const unit = text.charCodeAt(i)
    if (unit < 0x80) bytes += 1
    else if (unit < 0x800) bytes += 2
    else if (unit >= 0xd800 && unit <= 0xdbff && i + 1 < text.length
      && (text.charCodeAt(i + 1) & 0xfc00) === 0xdc00) { bytes += 4; i += 1 }
    else bytes += 3
  }
  return bytes
}

export function boundedStr(value: unknown, label: string, maxBytes: number): string {
  const text = str(value, label)
  if (text.length > maxBytes || utf8Bytes(text) > maxBytes) at(label, `exceeds ${maxBytes} UTF-8 bytes`)
  return text
}

export function boundedList(value: unknown, label: string, max: number): unknown[] {
  const items = list(value, label)
  if (items.length > max) at(label, `has ${items.length} items; the limit is ${max}`)
  return items
}

export function color(value: unknown, label: string): FrameColor {
  const source = record(value, label)
  const parsed: FrameColor = { role: str(source.role, `${label}.role`) }
  if (source.grade !== undefined) parsed.grade = source.grade === null ? null : num(source.grade, `${label}.grade`)
  if (source.ratio !== undefined) parsed.ratio = source.ratio === null ? null : num(source.ratio, `${label}.ratio`)
  return parsed
}

export function rect(value: unknown, label: string): FrameRect {
  const source = record(value, label)
  return { x: num(source.x, `${label}.x`), y: num(source.y, `${label}.y`), w: num(source.w, `${label}.w`), h: num(source.h, `${label}.h`) }
}

export function point(value: unknown, label: string): FramePoint {
  const source = list(value, label)
  if (source.length !== 2) at(label, 'must hold two world coordinates')
  return [num(source[0], `${label}[0]`), num(source[1], `${label}[1]`)]
}

export const points = (value: unknown, label: string): FramePoint[] =>
  list(value, label).map((entry, index) => point(entry, `${label}[${index}]`))

export function parseContext(value: unknown, label: string): DiscussionContext {
  const source = record(value, label)
  const kind = str(source.kind, `${label}.kind`)
  if (kind !== 'real' && kind !== 'proposal') at(`${label}.kind`, 'must be "real" or "proposal"')
  const parsed: DiscussionContext = { kind, edn: str(source.edn, `${label}.edn`) }
  if (source.name !== undefined && source.name !== null) parsed.name = str(source.name, `${label}.name`)
  if (source.proposalId !== undefined && source.proposalId !== null) parsed.proposalId = str(source.proposalId, `${label}.proposalId`)
  return parsed
}

export function parseSearchResults(value: unknown, label: string): SearchResult[] {
  return list(value, label).map((entry, index) => {
    const row = record(entry, `${label}[${index}]`)
    return {
      id: str(row.id, `${label}[${index}].id`), name: str(row.name, `${label}[${index}].name`),
      ns: str(row.ns, `${label}[${index}].ns`), label: str(row.label, `${label}[${index}].label`),
    }
  })
}

export const ednString = (text: string): string =>
  `"${text.replaceAll('\\', '\\\\').replaceAll('"', '\\"')}"`

export type FieldCheck = (value: unknown, label: string) => unknown

export function pick(source: Record<string, unknown>, label: string, schema: Record<string, FieldCheck>): Record<string, unknown> {
  const out: Record<string, unknown> = {}
  for (const [key, check] of Object.entries(schema)) out[key] = check(source[key], `${label}.${key}`)
  return out
}

export function nums(value: unknown, label: string, keys: readonly string[]): Record<string, number> {
  const source = record(value, label)
  const out: Record<string, number> = {}
  for (const key of keys) out[key] = num(source[key], `${label}.${key}`)
  return out
}
