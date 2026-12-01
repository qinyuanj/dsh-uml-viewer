import type { RequestStatusEntry, SessionStatus } from '@dsh-uml-viewer/contracts'
import { ENGLISH_TEXT, type PanelText } from './locale.js'
import { bindEscape, bindOutsideClick, el } from './popover.js'

const DONE_FADE_MS = 10_000

export const STATUSBAR_STYLE = `
.dsh-uml-viewer-statusbar { position: relative; display: flex; flex: 0 0 auto; align-items: center; gap: 8px; box-sizing: border-box; min-height: 22px; padding: 2px 8px; border-top: 1px solid var(--dsw-alias-border-l2); background: var(--dsw-alias-bg-layer-2); color: var(--dsw-alias-label-secondary); font: 12px/1.4 var(--dsw-font-family, system-ui); }
.dsh-uml-viewer-status-text { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.dsh-uml-viewer-status-text[hidden], .dsh-uml-viewer-request[hidden], .dsh-uml-viewer-request-more[hidden] { display: none; }
.dsh-uml-viewer-statusbar-live { position: absolute; width: 1px; height: 1px; padding: 0; margin: -1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; border: 0; }
.dsh-uml-viewer-statusbar[data-tone="error"] .dsh-uml-viewer-status-text, .dsh-uml-viewer-request[data-state="failed"], .dsh-uml-viewer-request-item[data-state="failed"] { color: var(--dsw-alias-state-error-primary); }
.dsh-uml-viewer-request { flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.dsh-uml-viewer-request-more { flex: 0 0 auto; padding: 0 4px; border: 1px solid var(--dsw-alias-border-l2); border-radius: 4px; background: transparent; color: inherit; font: inherit; cursor: pointer; }
.dsh-uml-viewer-request-more:hover, .dsh-uml-viewer-request-dismiss:hover { background: var(--dsw-alias-interactive-bg-hover); }
.dsh-uml-viewer-request-more:focus-visible, .dsh-uml-viewer-request-dismiss:focus-visible { outline: 1px solid var(--dsw-focus-ring-color); }
.dsh-uml-viewer-request-list { position: absolute; left: 4px; right: 4px; bottom: 100%; z-index: 50; max-height: 180px; overflow-x: hidden; overflow-y: auto; box-sizing: border-box; padding: 4px; margin-bottom: 2px; border: 1px solid var(--dsw-alias-border-l2); border-radius: 6px; background: var(--dsw-alias-bg-layer-2); box-shadow: var(--dsw-shadow-lv2, 0 4px 12px rgb(0 0 0 / 18%)); }
.dsh-uml-viewer-request-item { display: flex; align-items: center; gap: 6px; padding: 1px 2px; white-space: nowrap; }
.dsh-uml-viewer-request-item-text { flex: 1 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; }
.dsh-uml-viewer-request-dismiss { flex: 0 0 auto; margin-left: auto; padding: 0 4px; border: 0; border-radius: 4px; background: transparent; color: inherit; font: inherit; cursor: pointer; }
`

export interface StatusBarOptions { text?: PanelText; onDismiss?: (id: string) => void }
export interface StatusBar {
  readonly element: HTMLElement
  setStatus(code: SessionStatus | null): void
  setMessage(message: string | (() => string) | null): void
  setRequests(requests: readonly RequestStatusEntry[]): void
  dispose(): void
}

export function statusCodeText(text: PanelText, code: SessionStatus | null): string {
  if (code === null) return ''
  return code.code === 'missing-file' ? text.t('status.missingFile', { path: code.path }) : text.t('status.waitingDisplay')
}

function currentRequest(entries: readonly RequestStatusEntry[], seenFailures: ReadonlySet<string>): RequestStatusEntry | null {
  return entries.find(e => e.state === 'failed' && !seenFailures.has(e.id))
    ?? entries.find(e => e.state === 'running') ?? entries.find(e => e.state === 'queued') ?? entries.at(-1) ?? null
}

function requestText(text: PanelText, entry: RequestStatusEntry): string {
  const op = text.t(`request.op.${entry.op}` as const)
  const state = text.t(`request.state.${entry.state}` as const)
  const line = entry.target ? text.t('request.line', { op, target: entry.target.id, state }) : text.t('request.line.untargeted', { op, state })
  if (entry.state !== 'failed' || !entry.reason) return line
  return entry.exitCode === null
    ? text.t('request.failure', { line, reason: entry.reason })
    : text.t('request.failure.exitCode', { line, reason: entry.reason, code: String(entry.exitCode) })
}

let statusBarCounter = 0

export function mountStatusBar(host: HTMLElement, options: StatusBarOptions = {}): StatusBar {
  const text = options.text ?? ENGLISH_TEXT
  const doc = host.ownerDocument
  const element = el(doc, 'div', 'dsh-uml-viewer-statusbar')
  element.setAttribute('role', 'group')
  const line = el(doc, 'span', 'dsh-uml-viewer-status-text')
  const request = el(doc, 'span', 'dsh-uml-viewer-request')
  const more = el(doc, 'button', 'dsh-uml-viewer-request-more')
  more.type = 'button'
  more.hidden = true
  const listId = `dsh-uml-viewer-request-list-${++statusBarCounter}`
  more.setAttribute('aria-controls', listId)
  const live = el(doc, 'span', 'dsh-uml-viewer-statusbar-live')
  live.setAttribute('role', 'status')
  live.setAttribute('aria-live', 'polite')
  live.setAttribute('aria-atomic', 'true')
  element.append(line, request, more, live)

  let code: SessionStatus | null = null
  let message: string | (() => string) | null = null
  let requests: readonly RequestStatusEntry[] = []
  const faded = new Set<string>()
  const fadeTimers = new Map<string, ReturnType<typeof setTimeout>>()
  const seenFailures = new Set<string>()
  let current: RequestStatusEntry | null = null
  let lastSignature: string | null = null
  let opened = false
  let list: HTMLElement | null = null

  const visible = (): readonly RequestStatusEntry[] => requests.filter(e => !faded.has(e.id))
  const clearTimer = (id: string): void => { const t = fadeTimers.get(id); if (t !== undefined) clearTimeout(t); fadeTimers.delete(id) }
  const fade = (id: string): void => { clearTimer(id); if (!faded.has(id)) { faded.add(id); sync() } }

  const renderList = (): void => {
    if (visible().length < 2) opened = false
    if (!opened || visible().length < 2) { list?.remove(); list = null; more.setAttribute('aria-expanded', 'false'); return }
    if (!list) { list = el(doc, 'div', 'dsh-uml-viewer-request-list'); list.setAttribute('id', listId); list.setAttribute('role', 'list') }
    list.setAttribute('aria-label', text.t('request.queue'))
    more.setAttribute('aria-expanded', 'true')
    list.replaceChildren(...visible().map(entry => {
      const item = el(doc, 'div', 'dsh-uml-viewer-request-item')
      item.setAttribute('role', 'listitem')
      item.dataset.id = entry.id
      item.dataset.state = entry.state
      const reqLine = requestText(text, entry)
      const body = el(doc, 'span', 'dsh-uml-viewer-request-item-text', reqLine)
      body.setAttribute('title', reqLine)
      item.appendChild(body)
      if (entry.state === 'failed' && options.onDismiss) {
        const dismiss = el(doc, 'button', 'dsh-uml-viewer-request-dismiss', '\u00d7')
        dismiss.type = 'button'
        const title = text.t('request.dismiss', { line: reqLine })
        dismiss.setAttribute('aria-label', title)
        dismiss.setAttribute('title', title)
        dismiss.addEventListener('click', event => { event.preventDefault(); options.onDismiss?.(entry.id) })
        item.appendChild(dismiss)
      }
      return item
    }))
    if (element.children[element.children.length - 1] !== list) element.appendChild(list)
  }

  const render = (): void => {
    request.textContent = current ? requestText(text, current) : ''
    request.hidden = current === null
    request.dataset.state = current?.state ?? ''
    const waiting = visible().length - 1
    more.hidden = waiting < 1
    more.textContent = text.t('request.more', { count: String(Math.max(waiting, 0)) })
    more.setAttribute('aria-label', text.t('request.more.label', { count: String(Math.max(waiting, 0)) }))
    const statusMsg = typeof message === 'function' ? message() : message
    const reason = statusMsg !== null && current?.state === 'failed' && current.reason === statusMsg ? null : statusMsg
    const value = reason ?? statusCodeText(text, code)
    line.textContent = value
    line.hidden = value === ''
    live.textContent = [request.hidden ? '' : request.textContent, value].filter(Boolean).join('. ')
    element.dataset.code = code?.code ?? ''
    element.dataset.tone = reason ? 'error' : code === null ? 'none' : 'info'
    renderList()
  }

  const sync = (): void => {
    const entries = visible()
    const sig = entries.map(e => `${e.id}:${e.state}`).join('\n')
    if (sig !== lastSignature || (current !== null && !entries.some(e => e.id === current!.id))) {
      lastSignature = sig
      current = currentRequest(entries, seenFailures)
      if (current?.state === 'failed') seenFailures.add(current.id)
    }
    render()
  }

  const apply = (next: readonly RequestStatusEntry[]): void => {
    const before = new Set(requests.map(e => e.id))
    const states = new Map(requests.map(e => [e.id, e.state]))
    requests = next
    for (const id of [...fadeTimers.keys()]) if (!next.some(e => e.id === id)) clearTimer(id)
    for (const id of [...faded]) if (!next.some(e => e.id === id)) faded.delete(id)
    for (const id of [...seenFailures]) if (!next.some(e => e.id === id)) seenFailures.delete(id)
    if (next.some(e => !before.has(e.id) && (e.state === 'queued' || e.state === 'running'))) {
      for (const e of requests) if (e.state === 'done') fade(e.id)
    }
    for (const e of next) {
      if (e.state !== 'done' || faded.has(e.id) || fadeTimers.has(e.id) || states.get(e.id) === 'done') continue
      fadeTimers.set(e.id, setTimeout(() => fade(e.id), DONE_FADE_MS))
    }
  }

  const label = (): void => {
    element.setAttribute('aria-label', text.t('statusbar.label'))
    request.setAttribute('aria-label', text.t('request.label'))
  }
  const closeList = (): void => { opened = false; renderList() }
  more.addEventListener('click', e => { e.preventDefault(); opened = !opened; renderList() })
  const unOutside = bindOutsideClick(doc, () => opened, closeList, () => [element], true)
  const unEscape = bindEscape(doc, () => opened, closeList, () => more, true)
  label(); render()
  const unsubscribe = text.subscribe(() => { label(); render() })
  host.appendChild(element)
  return {
    element,
    setStatus(next) { code = next; render() },
    setMessage(next) { message = next; render() },
    setRequests(next) { apply(next); sync() },
    dispose() {
      unsubscribe(); unOutside(); unEscape()
      for (const id of [...fadeTimers.keys()]) clearTimer(id)
      list?.remove(); list = null; element.remove()
    },
  }
}
