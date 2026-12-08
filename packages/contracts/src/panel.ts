import type { BreadcrumbLevel, DiscussionContext, ProposalEntry, SearchResult, SessionState, SessionStatus } from './resident.js'
import { validateBreadcrumbs, validateProposalEntries, validateSessionState, validateSessionStatus } from './resident.js'
import type { SceneFrame } from './scene-frame.js'
import { validateSceneFrame } from './scene-frame.js'
import type { CardModel, SourceModel } from './overlays.js'
import { validateCardModel, validateSourceModel } from './overlays.js'
import type { QualityRequestOp } from './requests.js'
import { parseQualityRequestOp } from './requests.js'
import { normalizeRelativePath, parseElementId } from './tools.js'
import { parseProposalName } from './view-requests.js'
import type { RequestStatusEntry } from './request-status.js'
import { parseRequestStatusId, validateRequestStatusList } from './request-status.js'
import { at, bool, list, num, nums, optNum, optStr, parseContext, parseSearchResults, record, str } from './validate.js'

export const REMOTE_SERVICE = 'umlViewer'
export const PANEL_FONT_PATH = '/dsh-uml-viewer/font/SarasaMonoSC-Regular.ttf'

export type PanelEvent =
  | { kind: 'ready'; actions: string[] }
  | { kind: 'frame'; seq: number | null; frame: SceneFrame }
  | { kind: 'context'; context: DiscussionContext }
  | { kind: 'state'; state: SessionState; breadcrumbs: BreadcrumbLevel[]; status: SessionStatus | null; proposals: ProposalEntry[] }
  | { kind: 'search'; query: string; results: SearchResult[] }
  | { kind: 'refused'; reason: string }
  | { kind: 'failed'; reason: string }
  | { kind: 'request-status'; requests: RequestStatusEntry[] }

export type DeclutterMode = 'full' | 'arrows' | 'triangles' | 'elements' | 'classes'
export const DECLUTTER_MODES: readonly DeclutterMode[] = ['full', 'arrows', 'triangles', 'elements', 'classes']

export type PanelAction =
  | { action: 'viewport'; viewport: { width: number; height: number } }
  | { action: 'camera'; x: number; y: number; zoom: number }
  | { action: 'display'; path?: string }
  | { action: 'reload' } | { action: 'namespace-tree' } | { action: 'save' } | { action: 'close-card' }
  | { action: 'declutter'; mode?: DeclutterMode }
  | { action: 'back'; target?: string | null }
  | { action: 'drill-in'; id?: string; at?: [number, number] }
  | { action: 'select'; at: [number, number] | null }
  | { action: 'search'; query: string }
  | { action: 'locate'; id: string }
  | { action: 'context'; proposalId: string | null }
  | { action: 'card'; width?: number; viewHeight?: number }
  | { action: 'open-card'; id?: string; at?: [number, number] }
  | { action: 'scroll-card'; delta: number; viewHeight: number }
  | { action: 'open-source'; id: string; member?: string }
  | { action: 'quality-request'; request: QualityRequestOp; id: string }
  | { action: 'omit'; id: string }
  | { action: 'new-proposal'; name?: string }
  | { action: 'language'; language: string }
  | { action: 'dismiss-request'; id: string }

export interface PanelOwner { pageId: string; holderId: string }
export interface PanelAck { accepted: boolean; reason: string | null; card?: CardModel | null; source?: SourceModel }
export interface PanelCloseAck { closed: boolean }
export interface RemoteSchema { parse(value: unknown): unknown }
export interface RemoteCodec { readonly mode: 'strict'; readonly typeSymbol: string; readonly create: () => RemoteSchema }
export interface RemoteParameter {
  readonly name: string; readonly wire: string; readonly source: 'json' | 'lookup'; readonly lookup?: string; readonly codec: RemoteCodec
}
export interface RemoteDescriptor {
  readonly id: string; readonly service: string; readonly namespace: string; readonly method: string
  readonly mode?: 'stream'; readonly invocation: { readonly kind: 'direct' }
  readonly scope?: { readonly context: string; readonly wire: string }
  readonly parameters: readonly RemoteParameter[]; readonly cancellation?: { readonly parameter: 'signal' }
  readonly result: RemoteCodec
}

export function parsePanelOwner(value: unknown): PanelOwner {
  const source = record(value, 'panel owner')
  const pageId = str(source.pageId, 'panel owner.pageId')
  const holderId = str(source.holderId, 'panel owner.holderId')
  for (const id of [pageId, holderId]) {
    if (!/^[a-zA-Z0-9_-]{1,128}$/.test(id)) throw new Error('panel owner ids must contain 1–128 ASCII letters, digits, underscores or hyphens')
  }
  return { pageId, holderId }
}

export function parsePanelLanguage(value: unknown, label = 'language'): string | null {
  if (value === undefined || value === null) return null
  if (typeof value !== 'string' || !/^[A-Za-z0-9_-]{1,35}$/.test(value)) {
    throw new Error(`${label}: must be a locale tag of 1–35 ASCII letters, digits, underscores or hyphens`)
  }
  return value
}

function pointOrNull(value: unknown, label: string): [number, number] | null {
  if (value === null || value === undefined) return null
  if (!Array.isArray(value) || value.length !== 2) at(label, 'must be [x, y] or null')
  return [num(value[0], `${label}[0]`), num(value[1], `${label}[1]`)]
}

export function parsePanelEvent(value: unknown, label = 'panel event'): PanelEvent {
  const source = record(value, label)
  const kind = str(source.kind, `${label}.kind`)
  switch (kind) {
    case 'ready': return { kind, actions: list(source.actions, `${label}.actions`).map((e, i) => str(e, `${label}.actions[${i}]`)) }
    case 'frame': return { kind, seq: optNum(source.seq, `${label}.seq`), frame: validateSceneFrame(source.frame, `${label}.frame`) }
    case 'context': return { kind, context: parseContext(source.context, `${label}.context`) }
    case 'state': return { kind, state: validateSessionState(source.state, `${label}.state`),
      breadcrumbs: validateBreadcrumbs(source.breadcrumbs, `${label}.breadcrumbs`),
      status: validateSessionStatus(source.status, `${label}.status`),
      proposals: validateProposalEntries(source.proposals, `${label}.proposals`) }
    case 'search': return { kind, query: str(source.query, `${label}.query`), results: parseSearchResults(source.results, `${label}.results`) }
    case 'refused': case 'failed': return { kind, reason: str(source.reason, `${label}.reason`) }
    case 'request-status': return { kind, requests: validateRequestStatusList(source.requests, `${label}.requests`) }
    default: return at(`${label}.kind`, `unknown panel event ${JSON.stringify(source.kind)}`)
  }
}

function idOrPoint(action: 'drill-in' | 'open-card', source: Record<string, unknown>, label: string): PanelAction {
  const id = source.id === undefined || source.id === null ? undefined : str(source.id, `${label}.id`)
  const point = source.at === undefined || source.at === null ? undefined : pointOrNull(source.at, `${label}.at`)
  if (id === undefined && point === undefined) at(label, `${action} needs an id or a point`)
  return { action, ...(id === undefined ? {} : { id }), ...(point === undefined ? {} : { at: point! }) }
}

export function parsePanelAction(value: unknown, label = 'panel action'): PanelAction {
  const source = record(value, label)
  const action = str(source.action, `${label}.action`)
  switch (action) {
    case 'viewport': return { action, viewport: nums(source.viewport, `${label}.viewport`, ['width', 'height']) as { width: number; height: number } }
    case 'camera': return { action, x: num(source.x, `${label}.x`), y: num(source.y, `${label}.y`), zoom: num(source.zoom, `${label}.zoom`) }
    case 'display': {
      const path = source.path === undefined ? undefined : normalizeRelativePath('path', source.path)
      return path === undefined ? { action } : { action, path }
    }
    case 'reload': case 'namespace-tree': case 'save': case 'close-card': return { action }
    case 'declutter': {
      if (source.mode === undefined || source.mode === null) return { action }
      const mode = str(source.mode, `${label}.mode`)
      if (!(DECLUTTER_MODES as readonly string[]).includes(mode)) at(`${label}.mode`, `unknown declutter mode ${JSON.stringify(mode)}`)
      return { action, mode: mode as DeclutterMode }
    }
    case 'back': {
      const target = source.target === undefined ? undefined : source.target === null ? null : str(source.target, `${label}.target`)
      return target === undefined ? { action } : { action, target }
    }
    case 'drill-in': case 'open-card': return idOrPoint(action, source, label)
    case 'select': return { action, at: pointOrNull(source.at, `${label}.at`) }
    case 'search': return { action, query: str(source.query, `${label}.query`) }
    case 'locate': return { action, id: str(source.id, `${label}.id`) }
    case 'context': return { action, proposalId: optStr(source.proposalId, `${label}.proposalId`) }
    case 'card': {
      const width = optNum(source.width, `${label}.width`), viewHeight = optNum(source.viewHeight, `${label}.viewHeight`)
      return { action, ...(width === null ? {} : { width }), ...(viewHeight === null ? {} : { viewHeight }) }
    }
    case 'scroll-card': return { action, delta: num(source.delta, `${label}.delta`), viewHeight: num(source.viewHeight, `${label}.viewHeight`) }
    case 'open-source': {
      const member = optStr(source.member, `${label}.member`)
      return { action, id: str(source.id, `${label}.id`), ...(member === null ? {} : { member }) }
    }
    case 'omit': return { action, id: parseElementId(source.id, `${label}.id`) }
    case 'new-proposal': return source.name === undefined || source.name === null ? { action } : { action, name: parseProposalName(source.name) }
    case 'language': {
      const language = parsePanelLanguage(source.language, `${label}.language`)
      if (language === null) at(`${label}.language`, 'must be a locale tag')
      return { action, language }
    }
    case 'dismiss-request': return { action, id: parseRequestStatusId(source.id, `${label}.id`) }
    case 'quality-request': return { action, request: parseQualityRequestOp(source.request, `${label}.request`), id: parseElementId(source.id, `${label}.id`) }
    default: return at(`${label}.action`, `unknown panel action ${JSON.stringify(source.action)}`)
  }
}

function parseAck(value: unknown, label = 'panel ack'): PanelAck {
  const source = record(value, label)
  const ack: PanelAck = { accepted: bool(source.accepted, `${label}.accepted`), reason: optStr(source.reason, `${label}.reason`) }
  if (source.card === null) ack.card = null
  else if (source.card !== undefined) ack.card = validateCardModel(source.card, `${label}.card`)
  if (source.source !== undefined && source.source !== null) ack.source = validateSourceModel(source.source, `${label}.source`)
  return ack
}

function parseCloseAck(value: unknown, label = 'panel close ack'): PanelCloseAck {
  return { closed: bool(record(value, label).closed, `${label}.closed`) }
}

const codec = (name: string, parse: (value: unknown) => unknown, typeSymbol = `dsh-uml-viewer#${name}`): RemoteCodec =>
  ({ mode: 'strict', typeSymbol, create: () => ({ parse }) })

const agentParam = (): RemoteParameter => ({
  name: 'agent', wire: 'agentId', source: 'lookup', lookup: 'agent',
  codec: codec('SessionId', value => str(value, 'agentId'), '@deepseek-ai/dsh-session/types#SessionId'),
})

const jsonParam = (name: string, codecName: string, parse: (value: unknown) => unknown): RemoteParameter =>
  ({ name, wire: name, source: 'json', codec: codec(codecName, parse) })

const desc = (
  method: string, extra: RemoteParameter[], result: RemoteCodec, stream = false,
): RemoteDescriptor => ({
  id: `dsh-uml-viewer#umlViewer/${method}`, service: REMOTE_SERVICE, namespace: REMOTE_SERVICE, method,
  ...(stream ? { mode: 'stream' as const, cancellation: { parameter: 'signal' as const } } : {}),
  invocation: { kind: 'direct' }, scope: { context: 'agent', wire: 'agentId' },
  parameters: [agentParam(), ...extra], result,
})

const eventCodec = codec('PanelEvent', v => parsePanelEvent(v))
const closeCodec = codec('PanelCloseAck', v => parseCloseAck(v))
const ownerParam = jsonParam('owner', 'PanelOwner', parsePanelOwner)

export const REMOTE_DESCRIPTORS: readonly RemoteDescriptor[] = Object.freeze([
  desc('watchOwned', [ownerParam, jsonParam('language', 'PanelLanguage', v => parsePanelLanguage(v))], eventCodec, true),
  desc('closeOwned', [ownerParam], closeCodec),
  desc('watch', [], eventCodec, true),
  desc('action', [jsonParam('action', 'PanelAction', v => parsePanelAction(v))], codec('PanelAck', v => parseAck(v))),
  desc('close', [], closeCodec),
])

export const UML_VIEWER_REMOTE = Object.freeze({ package: 'dsh-uml-viewer', descriptors: REMOTE_DESCRIPTORS })
