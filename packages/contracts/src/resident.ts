import type { SceneFrame } from './scene-frame.js'
import { validateSceneFrame } from './scene-frame.js'
import type { CardModel, SourceModel } from './overlays.js'
import { validateCardModel, validateSourceModel } from './overlays.js'
import type { QualityTarget } from './requests.js'
import { validateQualityTarget } from './requests.js'
import { at, list, num, nums, optStr, parseContext, parseSearchResults, record, str } from './validate.js'

export const RESIDENT_SCHEMA = 'dsh-uml-viewer/resident' as const
export const RESIDENT_VERSION = 1 as const
export const SESSION_STATE_SCHEMA = 'dsh-uml-viewer/session-state' as const
const SESSION_STATE_VERSION = 1 as const

export interface DiscussionContext { kind: 'real' | 'proposal'; edn: string; name?: string; proposalId?: string }
export interface SearchResult { id: string; name: string; ns: string; label: string }
export interface BreadcrumbLevel { id: string | null; name: string }
export interface ProposalEntry { id: string; name: string }
export type SessionStatus = { code: 'waiting-display' } | { code: 'missing-file'; path: string }

export interface SessionState {
  schema: typeof SESSION_STATE_SCHEMA
  version: typeof SESSION_STATE_VERSION
  diagram: string | null
  loadedDiagram?: { version: 1; sha256: string } | null
  context: DiscussionContext | null
  focus: string[]
  proposalId: string | null
  openLayer: string | null
  declutter: string | null
  camera: { x: number; y: number; zoom: number }
  selected: string | null
  detail: string | null
}

export type ResidentEvent =
  | { version: 1; seq: unknown; event: 'ready'; schema: typeof RESIDENT_SCHEMA; frameSchema: string; frameVersion: number
      stateSchema: string; stateVersion: number; actions: string[] }
  | { version: 1; seq: unknown; event: 'frame'; frame: SceneFrame }
  | { version: 1; seq: unknown; event: 'search'; query: string; results: SearchResult[] }
  | { version: 1; seq: unknown; event: 'context'; context: DiscussionContext }
  | { version: 1; seq: unknown; event: 'state'; state: SessionState
      breadcrumbs: BreadcrumbLevel[]; status: SessionStatus | null; proposals: ProposalEntry[] }
  | { version: 1; seq: unknown; event: 'card'; card: CardModel | null }
  | { version: 1; seq: unknown; event: 'source'; source: SourceModel }
  | { version: 1; seq: unknown; event: 'quality-target'; target: QualityTarget }
  | { version: 1; seq: unknown; event: 'ack' }
  | { version: 1; seq: unknown; event: 'error'; message: string }

const EVENTS = new Set(['ready', 'frame', 'search', 'context', 'state', 'ack', 'error', 'card', 'source', 'quality-target'])
const STATUS_CODES: readonly SessionStatus['code'][] = ['waiting-display', 'missing-file']

function loadedDiagram(value: unknown, label: string): { version: 1; sha256: string } | null {
  if (value === null) return null
  const source = record(value, label)
  if (source.version !== 1) at(`${label}.version`, 'must be 1')
  const sha256 = str(source.sha256, `${label}.sha256`)
  if (!/^[a-f0-9]{64}$/.test(sha256)) at(`${label}.sha256`, 'must be a lowercase SHA-256 hex digest')
  return { version: 1, sha256 }
}

export function validateProposalEntries(value: unknown, label = 'proposals'): ProposalEntry[] {
  if (value === null || value === undefined) return []
  return list(value, label).map((entry, i) => {
    const row = record(entry, `${label}[${i}]`)
    const id = str(row.id, `${label}[${i}].id`)
    if (!id) at(`${label}[${i}].id`, 'must not be empty')
    const name = str(row.name, `${label}[${i}].name`)
    if (!name) at(`${label}[${i}].name`, 'must not be empty')
    return { id, name }
  })
}

export function validateBreadcrumbs(value: unknown, label = 'breadcrumbs'): BreadcrumbLevel[] {
  if (value === null || value === undefined) return []
  return list(value, label).map((entry, i) => {
    const row = record(entry, `${label}[${i}]`)
    if (row.id === undefined) at(`${label}[${i}].id`, 'must be an EDN id or null')
    const id = row.id === null ? null : str(row.id, `${label}[${i}].id`)
    const name = str(row.name, `${label}[${i}].name`)
    if (!name) at(`${label}[${i}].name`, 'must not be empty')
    return { id, name }
  })
}

export function validateSessionStatus(value: unknown, label = 'status'): SessionStatus | null {
  if (value === null || value === undefined) return null
  const source = record(value, label)
  const code = str(source.code, `${label}.code`)
  if (!(STATUS_CODES as readonly string[]).includes(code)) at(`${label}.code`, `unknown status code ${JSON.stringify(code)}`)
  const allowed = code === 'missing-file' ? ['path'] : []
  for (const key of Object.keys(source)) {
    if (key !== 'code' && !allowed.includes(key)) at(`${label}.${key}`, `not a parameter of ${code}`)
  }
  return code === 'missing-file' ? { code: 'missing-file', path: str(source.path, `${label}.path`) } : { code: 'waiting-display' }
}

export function validateSessionState(value: unknown, label = 'session state'): SessionState {
  const source = record(value, label)
  if (source.schema !== SESSION_STATE_SCHEMA) at(`${label}.schema`, `must be ${JSON.stringify(SESSION_STATE_SCHEMA)}`)
  if (source.version !== SESSION_STATE_VERSION) at(`${label}.version`, `must be ${SESSION_STATE_VERSION}`)
  return {
    schema: SESSION_STATE_SCHEMA, version: SESSION_STATE_VERSION,
    diagram: optStr(source.diagram, `${label}.diagram`),
    ...(source.loadedDiagram === undefined ? {} : { loadedDiagram: loadedDiagram(source.loadedDiagram, `${label}.loadedDiagram`) }),
    context: source.context === null || source.context === undefined ? null : parseContext(source.context, `${label}.context`),
    focus: list(source.focus, `${label}.focus`).map((entry, i) => str(entry, `${label}.focus[${i}]`)),
    proposalId: optStr(source.proposalId, `${label}.proposalId`),
    openLayer: optStr(source.openLayer, `${label}.openLayer`),
    declutter: optStr(source.declutter, `${label}.declutter`),
    camera: nums(source.camera, `${label}.camera`, ['x', 'y', 'zoom']) as SessionState['camera'],
    selected: optStr(source.selected, `${label}.selected`),
    detail: optStr(source.detail, `${label}.detail`),
  }
}

export function validateResidentEvent(value: unknown, label = 'resident event'): ResidentEvent | null {
  const source = record(value, label)
  if (source.version !== RESIDENT_VERSION) at(`${label}.version`, `must be ${RESIDENT_VERSION}`)
  const event = str(source.event, `${label}.event`)
  if (!EVENTS.has(event)) return null
  const seq = source.seq ?? null
  switch (event) {
    case 'ready':
      if (source.schema !== RESIDENT_SCHEMA) at(`${label}.schema`, `must be ${JSON.stringify(RESIDENT_SCHEMA)}`)
      return { version: RESIDENT_VERSION, seq, event, schema: RESIDENT_SCHEMA,
        frameSchema: str(source.frameSchema, `${label}.frameSchema`), frameVersion: num(source.frameVersion, `${label}.frameVersion`),
        stateSchema: str(source.stateSchema, `${label}.stateSchema`), stateVersion: num(source.stateVersion, `${label}.stateVersion`),
        actions: list(source.actions, `${label}.actions`).map((entry, i) => str(entry, `${label}.actions[${i}]`)) }
    case 'frame': return { version: RESIDENT_VERSION, seq, event, frame: validateSceneFrame(source.frame, `${label}.frame`) }
    case 'search': return { version: RESIDENT_VERSION, seq, event, query: str(source.query, `${label}.query`),
      results: parseSearchResults(source.results, `${label}.results`) }
    case 'context': return { version: RESIDENT_VERSION, seq, event, context: parseContext(source.context, `${label}.context`) }
    case 'state': return { version: RESIDENT_VERSION, seq, event, state: validateSessionState(source.state, `${label}.state`),
      breadcrumbs: validateBreadcrumbs(source.breadcrumbs, `${label}.breadcrumbs`),
      status: validateSessionStatus(source.status, `${label}.status`),
      proposals: validateProposalEntries(source.proposals, `${label}.proposals`) }
    case 'card': return { version: RESIDENT_VERSION, seq, event, card: source.card === null ? null : validateCardModel(source.card, `${label}.card`) }
    case 'source': return { version: RESIDENT_VERSION, seq, event, source: validateSourceModel(source.source, `${label}.source`) }
    case 'quality-target': return { version: RESIDENT_VERSION, seq, event, target: validateQualityTarget(source.target, `${label}.target`) }
    case 'ack': return { version: RESIDENT_VERSION, seq, event }
    default: return { version: RESIDENT_VERSION, seq, event: 'error', message: str(source.message, `${label}.message`) }
  }
}

export function parseResidentLine(line: string): ResidentEvent | null {
  if (line.includes('\n') || line.includes('\r')) throw new Error('resident line must not contain a line break')
  let value: unknown
  try { value = JSON.parse(line) } catch { throw new Error(`resident stdout line is not JSON: ${line.slice(0, 80)}`) }
  return validateResidentEvent(value)
}

export function residentAction(action: { action: string } & Record<string, unknown>, seq: number): string {
  return JSON.stringify({ version: RESIDENT_VERSION, seq, ...action })
}
