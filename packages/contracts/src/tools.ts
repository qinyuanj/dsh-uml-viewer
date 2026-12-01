import type { PanelRequestTarget } from './requests.js'
import { record } from './validate.js'

export type QualityOperation = 'crap' | 'mutate' | 'dry'

const KEYWORD = /^:[^\s,()[\]{}"';@^`~\\:][^\s,()[\]{}"';@^`~\\]*$/
const REQUEST_ID = /^[0-9a-f]{32}$/
const DEVICE_NAME = /^(con|prn|aux|nul|com[1-9]|lpt[1-9])(\..*)?$/i
const CONTROL = /[\u0000-\u001f\u007f]/

export function parseElementId(value: unknown, label: string): string {
  if (typeof value !== 'string') throw new Error(`${label} must be a string`)
  if (!KEYWORD.test(value)) throw new Error(`${label} must be one EDN keyword id such as :core.order`)
  return value
}

export function parseElementTarget(value: unknown, label: string): PanelRequestTarget | null {
  if (value === null) return null
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error(`${label} must be an object or null`)
  const source = value as Record<string, unknown>
  const id = parseElementId(source.id, `${label} id`)
  const kind = source.kind
  if (kind !== 'class' && kind !== 'component') throw new Error(`${label} kind must be class or component`)
  return { id, kind }
}

export interface ToolResultRecord<Operation extends 'ir' | 'display' | QualityOperation = 'ir' | 'display' | QualityOperation> {
  version: 1; operation: Operation; projectRoot: string; exitCode: number | null
  validResult: boolean; crapScope: 'targets' | 'whole-tree' | null; configured: boolean; tool: string
}

export interface IrResult extends ToolResultRecord<'ir'> {
  operation: 'ir'; status: 'ok' | 'error' | 'refused'; reason: string | null; stdout: string; stderr: string; truncated: boolean
}
export interface IrRequest { policy?: string; output?: string; request?: string }

export function parseRequestId(value: unknown, label: string): string {
  if (typeof value !== 'string' || !REQUEST_ID.test(value)) throw new Error(`${label} must be a panel request id (32 lowercase hex digits)`)
  return value
}

function assertComponents(field: string, value: string, parts: string[]): void {
  if (CONTROL.test(value)) throw new Error(`${field} must not contain control characters`)
  if (value.includes(':')) throw new Error(`${field} must not name an alternate data stream`)
  for (const part of parts) {
    if (part.endsWith('.') || part.endsWith(' ')) throw new Error(`${field} must not end a path segment in a dot or a space`)
    if (DEVICE_NAME.test(part)) throw new Error(`${field} must not be a Windows device name`)
  }
}

export function normalizeRelativePath(field: string, value: unknown): string {
  if (typeof value !== 'string' || !value.trim() || value.includes('\0')) throw new Error(`${field} must be a nonempty path without NUL`)
  const parts = value.replaceAll('\\', '/').split('/')
  if (value.startsWith('/') || /^[a-zA-Z]:/.test(value) || parts.includes('..') || parts.includes('.') || parts.includes('')) {
    throw new Error(`${field} must be a normalized relative path inside the session cwd`)
  }
  assertComponents(field, value, parts)
  return value
}

function normalizeCopyPath(field: string, value: unknown): string {
  if (typeof value !== 'string' || !value.trim()) throw new Error(`${field} must be a nonempty path`)
  if (CONTROL.test(value)) throw new Error(`${field} must not contain control characters`)
  if (value.startsWith('/') || /^[a-zA-Z]:/.test(value)) throw new Error(`${field} must be a path relative to the project root, not an absolute path`)
  const parts = value.replaceAll('\\', '/').split('/')
  if (parts[0] !== '..') throw new Error(`${field} must leave the project root with one leading ..`)
  const rest = parts.slice(1)
  if (rest.length === 0) throw new Error(`${field} must name a path in the parent directory, not the parent itself`)
  if (rest.includes('..')) throw new Error(`${field} accepts at most one leading ..`)
  if (rest.includes('') || rest.includes('.')) throw new Error(`${field} must be normalized, with no empty or . segments`)
  assertComponents(field, value, rest)
  return ['..', ...rest].join('/')
}

export function parseIrRequest(value: unknown): IrRequest {
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error('IR arguments must be an object')
  const request: IrRequest = {}
  for (const [key, field] of Object.entries(value)) {
    if (key === 'request') request.request = parseRequestId(field, 'request')
    else if (key === 'policy' || key === 'output') request[key] = normalizeRelativePath(key, field)
    else throw new Error(`Unknown IR argument: ${key}`)
  }
  return request
}

const NULLABLE_STR = { oneOf: [{ type: 'string' }, { type: 'null' }] } as const
const BASE_RESULT_PROPS = {
  version: { type: 'integer', const: 1 }, projectRoot: { type: 'string' },
  exitCode: { oneOf: [{ type: 'integer' }, { type: 'null' }] }, validResult: { type: 'boolean' },
  crapScope: { type: 'null', const: null }, configured: { type: 'boolean' }, tool: { type: 'string' },
  status: { type: 'string', enum: ['ok', 'error', 'refused'] }, reason: NULLABLE_STR,
} as const

export const IR_PARAMETERS = {
  type: 'object', additionalProperties: false,
  properties: {
    policy: { type: 'string', description: 'Normalized policy path relative to the session cwd, with no .. segments. Defaults to examples/<directory>.policy.edn, the first sorted examples/*.policy.edn, then policy.edn.' },
    output: { type: 'string', description: 'Normalized IR output path relative to the session cwd, with no .. segments. Omit to use the policy :out, else diagram.edn.' },
    request: { type: 'string', pattern: '^[0-9a-f]{32}$', description: 'The :request id of the UML viewer panel request (:omit or :new-proposal) this IR answers. Such a request needs no quality refresh, so uml_ir runs even after a failed quality call; each id is single-use and valid only in the session that received it. Omit it for any other IR.' },
  },
} as const

export const IR_RESULT_SCHEMA = {
  type: 'object', additionalProperties: false,
  required: ['version', 'operation', 'projectRoot', 'exitCode', 'validResult', 'crapScope', 'configured', 'tool', 'status', 'reason', 'stdout', 'stderr', 'truncated'],
  properties: { ...BASE_RESULT_PROPS, operation: { type: 'string', const: 'ir' }, stdout: { type: 'string' }, stderr: { type: 'string' }, truncated: { type: 'boolean' } },
}

export interface QualityResult extends ToolResultRecord<QualityOperation> { exitCode: number; reason: string | null }
export interface QualityToolResult extends ToolResultRecord<QualityOperation> { exitCode: number | null; reason: string | null }

const QUALITY_KEYS = ['version', 'operation', 'projectRoot', 'exitCode', 'validResult', 'crapScope', 'configured', 'tool', 'reason'] as const

function checkQualityFields(source: Record<string, unknown>, strict: boolean, expected?: QualityOperation): QualityToolResult {
  const prefix = strict ? 'quality result' : 'quality tool result'
  const { version, operation, projectRoot, exitCode, validResult, crapScope, configured, tool, reason } = source
  if (operation !== 'crap' && operation !== 'mutate' && operation !== 'dry') throw new Error(`${prefix} operation must be crap, mutate or dry`)
  if (expected !== undefined && operation !== expected) throw new Error(`${prefix} operation must be ${expected}`)
  if (version !== 1) throw new Error(`${prefix} version must be 1`)
  if (typeof projectRoot !== 'string' || (strict && !projectRoot)) throw new Error(`${prefix} projectRoot must be a ${strict ? 'nonempty ' : ''}string`)
  const validCode = typeof exitCode === 'number' && Number.isInteger(exitCode) && exitCode >= 0 && exitCode <= 255
  if (strict ? !validCode : (exitCode !== null && !validCode)) {
    throw new Error(`${prefix} exitCode must be an integer 0-255${strict ? '' : ' or null'}`)
  }
  if (typeof validResult !== 'boolean' || typeof configured !== 'boolean') throw new Error(`${prefix} validResult and configured must be booleans`)
  if (crapScope !== null && crapScope !== 'targets' && crapScope !== 'whole-tree') throw new Error(`${prefix} crapScope must be targets, whole-tree or null`)
  if (operation !== 'crap' && crapScope !== null) throw new Error(`${prefix} crapScope is null outside crap`)
  if (typeof tool !== 'string' || !tool) throw new Error(`${prefix} tool must be nonempty`)
  if (reason !== null && typeof reason !== 'string') throw new Error(`${prefix} reason must be a string or null`)
  if (reason !== null && validResult) throw new Error(strict ? 'a refusal is never a valid result' : 'a quality refusal is never a valid result')
  return { version, operation, projectRoot, exitCode: exitCode as number | null, validResult, crapScope, configured, tool, reason }
}

export function parseQualityResult(line: string): QualityResult {
  const source = record(JSON.parse(line), 'quality result')
  for (const key of Object.keys(source)) {
    if (!(QUALITY_KEYS as readonly string[]).includes(key)) throw new Error(`unknown quality result field: ${key}`)
  }
  for (const key of QUALITY_KEYS) if (!(key in source)) throw new Error(`missing quality result field: ${key}`)
  return checkQualityFields(source, true) as QualityResult
}

export function validateQualityToolResult(value: unknown, expected?: QualityOperation): QualityToolResult {
  return checkQualityFields(record(value, 'quality tool result'), false, expected)
}

function targetPaths(field: string, value: unknown, required: boolean): string[] {
  if (value === undefined && !required) return []
  if (!Array.isArray(value)) throw new Error(`${field} must be an array of project-relative paths`)
  if (required && value.length === 0) throw new Error(`${field} needs at least one project-relative path`)
  return value.map((target, index) => {
    const normalized = normalizeRelativePath(`${field}[${index}]`, target)
    if (normalized.startsWith('-')) throw new Error(`${field}[${index}] must name a file or directory, not a command option`)
    return normalized
  })
}

export function parseQualityToolRequest(operation: QualityOperation, value: unknown): string[] {
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error(`${operation} arguments must be an object`)
  const request = value as Record<string, unknown>
  const allowed = operation === 'dry' ? [] : operation === 'crap' ? ['targets'] : ['targets', 'mutateAll', 'copy']
  for (const key of Object.keys(request)) {
    if (!allowed.includes(key)) throw new Error(`Unknown uml_${operation} argument: ${key}`)
  }
  if (operation === 'dry') return []
  if (operation === 'crap') return targetPaths('targets', request.targets, false)
  if (request.mutateAll !== undefined && typeof request.mutateAll !== 'boolean') throw new Error('mutateAll must be a boolean')
  const copies = request.copy === undefined ? []
    : Array.isArray(request.copy) ? request.copy.map((p, i) => normalizeCopyPath(`copy[${i}]`, p))
    : (() => { throw new Error('copy must be an array of paths outside the project root') })()
  const targets = targetPaths('targets', request.targets, true)
  return [...(request.mutateAll === true ? ['--mutate-all'] : []), ...copies.flatMap(c => ['--copy', c]), ...targets]
}

const TARGETS_PARAMETER = {
  type: 'array', items: { type: 'string' },
  description: 'Project-relative files or directories inside the session cwd, in order, with no .. segments or command options.',
} as const

export const CRAP_PARAMETERS = {
  type: 'object', additionalProperties: false,
  properties: { targets: { ...TARGETS_PARAMETER, description: 'Optional files for a configured CRAP operation that declares target scope. The standard CRAP route still measures its declared whole tree.' } },
} as const

export const MUTATE_PARAMETERS = {
  type: 'object', additionalProperties: false, required: ['targets'],
  properties: {
    targets: { ...TARGETS_PARAMETER, minItems: 1, description: 'Every target file or directory for this differential mutation, in one call. They share one coverage run and baseline; each still gets its snapshot. Do not split them across calls.' },
    mutateAll: { type: 'boolean', description: 'Re-test all mutants in exactly these targets (the binary’s --mutate-all) instead of reusing previous outcomes.' },
    copy: { type: 'array', items: { type: 'string' }, description: 'Paths beside the project root that copy isolation must show beside every command’s copy (the binary’s --copy), each relative to --root and leaving the project root through a single leading `..`; a path that stays inside the root is already in the copy. They must exist, which the binary checks; this tool checks only the shape. Omit when the project needs nothing outside its root.' },
  },
} as const

export const DRY_PARAMETERS = { type: 'object', additionalProperties: false, properties: {} } as const

export const QUALITY_RESULT_SCHEMA = {
  type: 'object', additionalProperties: false, required: [...QUALITY_KEYS],
  properties: {
    version: { type: 'integer', const: 1 }, operation: { type: 'string', enum: ['crap', 'mutate', 'dry'] },
    projectRoot: { type: 'string' }, exitCode: { oneOf: [{ type: 'integer' }, { type: 'null' }] },
    validResult: { type: 'boolean' }, crapScope: { oneOf: [{ type: 'string', enum: ['targets', 'whole-tree'] }, { type: 'null' }] },
    configured: { type: 'boolean' }, tool: { type: 'string' }, reason: NULLABLE_STR,
  },
}

export interface DisplayRequest { path?: string }
export interface DisplayResult extends ToolResultRecord<'display'> {
  operation: 'display'; path: string | null; status: 'ok' | 'error' | 'refused'; reason: string | null; target: PanelRequestTarget | null
}

export function parseDisplayRequest(value: unknown): DisplayRequest {
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error('uml_display arguments must be an object')
  const request: DisplayRequest = {}
  for (const [key, field] of Object.entries(value)) {
    if (key !== 'path') throw new Error(`Unknown uml_display argument: ${key}`)
    request.path = normalizeRelativePath(key, field)
  }
  return request
}

export const DISPLAY_PARAMETERS = {
  type: 'object', additionalProperties: false,
  properties: { path: { type: 'string', description: 'Normalized diagram (IR) path relative to the session cwd, with no .. segments. Omit to show the diagram the latest successful uml_ir wrote.' } },
} as const

export const DISPLAY_RESULT_SCHEMA = {
  type: 'object', additionalProperties: false,
  required: ['version', 'operation', 'projectRoot', 'path', 'exitCode', 'validResult', 'crapScope', 'configured', 'tool', 'status', 'reason', 'target'],
  properties: {
    ...BASE_RESULT_PROPS, operation: { type: 'string', const: 'display' }, path: NULLABLE_STR, exitCode: { type: 'null', const: null },
    target: { oneOf: [{ type: 'object', additionalProperties: false, required: ['id', 'kind'],
      properties: { id: { type: 'string' }, kind: { type: 'string', enum: ['class', 'component'] } } }, { type: 'null' }] },
  },
}

export function validateDisplayResult(value: unknown): DisplayResult {
  const source = record(value, 'display result')
  if (source.version !== 1) throw new Error('display result.version: must be 1')
  if (source.operation !== 'display') throw new Error('display result.operation: must be display')
  if (!['ok', 'error', 'refused'].includes(source.status as string)) throw new Error('display result.status: must be ok, error or refused')
  if (typeof source.projectRoot !== 'string') throw new Error('display result.projectRoot: must be a string')
  if (source.path !== null && typeof source.path !== 'string') throw new Error('display result.path: must be a string or null')
  if (source.exitCode !== null) throw new Error('display result.exitCode: must be null')
  if (typeof source.validResult !== 'boolean') throw new Error('display result.validResult: must be a boolean')
  if (source.crapScope !== null) throw new Error('display result.crapScope: must be null')
  if (typeof source.configured !== 'boolean') throw new Error('display result.configured: must be a boolean')
  if (typeof source.tool !== 'string') throw new Error('display result.tool: must be a string')
  if (source.reason !== null && typeof source.reason !== 'string') throw new Error('display result.reason: must be a string or null')
  parseElementTarget(source.target, 'display result.target')
  return source as unknown as DisplayResult
}
