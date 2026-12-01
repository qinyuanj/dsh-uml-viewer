import { normalizeRelativePath, parseElementId } from './tools.js'
import { ednString, oneOf, record } from './validate.js'

export type QualityRequestOp = 'refresh-crap' | 'refresh-mutate' | 'refresh-mutate-all'
export const QUALITY_REQUESTS: readonly QualityRequestOp[] = Object.freeze(['refresh-crap', 'refresh-mutate', 'refresh-mutate-all'])
export interface PanelRequestTarget { id: string; kind: 'class' | 'component' }
export interface PanelRequest { op: QualityRequestOp; target: PanelRequestTarget; files: string[] }
export interface QualityTarget { id: string; kind: PanelRequestTarget['kind']; files: string[] }
export const QUALITY_TARGET_LIMITS = Object.freeze({ files: 4096, pathBytes: 4096, eventBytes: 1024 * 1024 })
export const PANEL_REQUEST_HEADER = 'UML viewer panel request:'

export function parseQualityRequestOp(value: unknown, label: string): QualityRequestOp {
  return oneOf(value, QUALITY_REQUESTS, label)
}

function byteOrder(a: Uint8Array, b: Uint8Array): number {
  const shared = Math.min(a.length, b.length)
  for (let i = 0; i < shared; i += 1) {
    const diff = a[i]! - b[i]!
    if (diff !== 0) return diff
  }
  return a.length - b.length
}

export function validateQualityTarget(value: unknown, label = 'quality target', expectedId?: string): QualityTarget {
  const source = record(value, label)
  const id = parseElementId(source.id, `${label} id`)
  const encoder = new TextEncoder()
  if (encoder.encode(id).length > QUALITY_TARGET_LIMITS.pathBytes) throw new Error(`${label} id exceeds ${QUALITY_TARGET_LIMITS.pathBytes} bytes`)
  if (expectedId !== undefined && id !== expectedId) throw new Error(`${label} id ${id} does not match the requested ${expectedId}`)
  const kind = source.kind
  if (kind !== 'class' && kind !== 'component') throw new Error(`${label} kind must be class or component`)
  if (!Array.isArray(source.files) || source.files.length === 0) throw new Error(`${label} files must be a nonempty array`)
  if (source.files.length > QUALITY_TARGET_LIMITS.files) throw new Error(`${label} files has ${source.files.length} entries; the limit is ${QUALITY_TARGET_LIMITS.files}`)
  const files = source.files.map((file, i) => normalizeRelativePath(`${label} files[${i}]`, file))
  let previous: Uint8Array | null = null
  files.forEach((file, i) => {
    if (file.includes('\\')) throw new Error(`${label} files[${i}] must use forward slashes`)
    if (file.startsWith('-')) throw new Error(`${label} files[${i}] must not be a command option`)
    const bytes = encoder.encode(file)
    if (bytes.length > QUALITY_TARGET_LIMITS.pathBytes) throw new Error(`${label} files[${i}] is ${bytes.length} bytes; the limit is ${QUALITY_TARGET_LIMITS.pathBytes}`)
    if (previous) {
      const order = byteOrder(previous, bytes)
      if (order === 0) throw new Error(`${label} files has a duplicate: ${file}`)
      if (order > 0) throw new Error(`${label} files must be in ascending path order: ${files[i - 1]} then ${file}`)
    }
    previous = bytes
  })
  const target: QualityTarget = { id, kind, files }
  if (encoder.encode(JSON.stringify(target)).length > QUALITY_TARGET_LIMITS.eventBytes - 256) {
    throw new Error(`${label} exceeds ${QUALITY_TARGET_LIMITS.eventBytes - 256} payload bytes`)
  }
  return target
}

export function validatePanelRequest(value: unknown): PanelRequest {
  const source = record(value, 'panel request')
  const op = parseQualityRequestOp(source.op, 'panel request op')
  const target = record(source.target, 'panel request target')
  const valid = validateQualityTarget({ id: target.id, kind: target.kind, files: source.files }, 'panel request target')
  return { op, target: { id: valid.id, kind: valid.kind }, files: valid.files }
}

export function renderPanelRequest(request: PanelRequest): string {
  const valid = validatePanelRequest(request)
  return `${PANEL_REQUEST_HEADER}\n{:op :${valid.op} :target {:id ${valid.target.id} :kind :${valid.target.kind}} :files [${valid.files.map(ednString).join(' ')}]}`
}
