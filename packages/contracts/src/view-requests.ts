import type { DiscussionContext } from './resident.js'
import type { PanelRequestTarget } from './requests.js'
import { PANEL_REQUEST_HEADER } from './requests.js'
import { parseElementId, parseRequestId } from './tools.js'
import { ednString, utf8Bytes } from './validate.js'

const LIMITS = { contextBytes: 4096, nameBytes: 256 } as const
const LINE_BREAK = /[\u0000-\u001f\u007f\u2028\u2029]/

export interface OmitRequest { target: PanelRequestTarget; context: DiscussionContext; request: string }
export interface NewProposalRequest { name: string; request: string }

function contextEdn(context: DiscussionContext): string {
  const { edn, kind } = context
  if (typeof edn !== 'string' || LINE_BREAK.test(edn)) throw new Error('discussion context edn must be one line of EDN')
  if (utf8Bytes(edn) > LIMITS.contextBytes) throw new Error(`discussion context edn exceeds ${LIMITS.contextBytes} bytes`)
  if (kind !== 'real' && kind !== 'proposal') throw new Error('discussion context kind must be real or proposal')
  if (!edn.endsWith('}') || !(edn === `{:context :${kind}}` || edn.startsWith(`{:context :${kind} `))) {
    throw new Error(`discussion context edn must be a {:context :${kind} …} map`)
  }
  return edn
}

const msg = (body: string): string => `${PANEL_REQUEST_HEADER}\n${body}`

export function renderOmitRequest(omit: OmitRequest): string {
  const id = parseElementId(omit.target.id, 'omit target id')
  const { kind } = omit.target
  if (kind !== 'class' && kind !== 'component') throw new Error('omit target kind must be class or component')
  return msg(`{:op :omit :target {:id ${id} :kind :${kind}} :context ${contextEdn(omit.context)} :request "${parseRequestId(omit.request, 'omit request')}"}`)
}

export function renderContextRequest(context: DiscussionContext): string {
  return msg(`{:op :context :context ${contextEdn(context)}}`)
}

export function parseProposalName(value: unknown): string {
  if (typeof value !== 'string') throw new Error('proposal name must be a string')
  const name = value.trim()
  if (!name) throw new Error('proposal name must not be empty')
  if (LINE_BREAK.test(name)) throw new Error('proposal name must be one line of text')
  if (utf8Bytes(name) > LIMITS.nameBytes) throw new Error(`proposal name exceeds ${LIMITS.nameBytes} bytes`)
  return name
}

const pad = (v: number, w = 2): string => String(v).padStart(w, '0')

export function defaultProposalName(date: Date): string {
  return `${pad(date.getFullYear(), 4)}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`
}

export function renderNewProposalRequest(proposal: NewProposalRequest): string {
  return msg(`{:op :new-proposal :name ${ednString(parseProposalName(proposal.name))} :request "${parseRequestId(proposal.request, 'new-proposal request')}"}`)
}
