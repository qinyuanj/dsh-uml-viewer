import type { PanelRequestTarget, QualityRequestOp } from './requests.js'
import { QUALITY_REQUESTS } from './requests.js'
import { parseElementTarget } from './tools.js'
import { at, list, oneOf, record } from './validate.js'

export type RequestState = 'queued' | 'running' | 'done' | 'failed'
export type RequestOp = QualityRequestOp | 'omit' | 'context' | 'new-proposal'
export interface RequestStatusEntry {
  id: string; op: RequestOp; target: PanelRequestTarget | null; state: RequestState; reason: string | null; exitCode: number | null
}

const REQUEST_STATES: readonly RequestState[] = ['queued', 'running', 'done', 'failed']
const REQUEST_OPS: readonly RequestOp[] = [...QUALITY_REQUESTS, 'omit', 'context', 'new-proposal']

export function parseRequestStatusId(value: unknown, label = 'request id'): string {
  if (typeof value !== 'string' || !/^[A-Za-z0-9_-]{1,128}$/.test(value)) {
    at(label, 'must be 1–128 ASCII letters, digits, underscores or hyphens')
  }
  return value
}

function validateEntry(value: unknown, label: string): RequestStatusEntry {
  const source = record(value, label)
  const id = parseRequestStatusId(source.id, `${label}.id`)
  const op = oneOf(source.op, REQUEST_OPS, `${label}.op`)
  const target = parseElementTarget(source.target ?? null, `${label}.target`)
  const state = oneOf(source.state, REQUEST_STATES, `${label}.state`)
  const reason = source.reason === null || source.reason === undefined ? null : source.reason
  if (reason !== null && typeof reason !== 'string') at(`${label}.reason`, 'must be a string or null')
  if (state === 'failed' && !reason) at(`${label}.reason`, 'a failed request must say why')
  if (state !== 'failed' && reason !== null) at(`${label}.reason`, 'only a failed request has a reason')
  const exitCode = source.exitCode === null || source.exitCode === undefined ? null : source.exitCode
  if (exitCode !== null && (typeof exitCode !== 'number' || !Number.isInteger(exitCode))) at(`${label}.exitCode`, 'must be an integer or null')
  return { id, op, target, state, reason, exitCode }
}

export function validateRequestStatusList(value: unknown, label = 'requests'): RequestStatusEntry[] {
  const seen = new Set<string>()
  return list(value, label).map((entry, i) => {
    const parsed = validateEntry(entry, `${label}[${i}]`)
    if (seen.has(parsed.id)) at(`${label}[${i}].id`, `duplicate request id ${parsed.id}`)
    seen.add(parsed.id)
    return parsed
  })
}
