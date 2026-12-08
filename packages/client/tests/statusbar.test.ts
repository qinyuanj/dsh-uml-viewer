import { afterEach, describe, expect, it, vi } from 'vitest'
import type { RequestStatusEntry } from '@dsh-uml-viewer/contracts'
import { mountStatusBar, statusCodeText } from '../src/statusbar.js'
import { ENGLISH_TEXT } from '../src/locale.js'
import { Element, makeDocument } from './dom.js'

afterEach(() => vi.useRealTimers())

const childOf = (root: HTMLElement, cls: string): Element | null =>
  (root as unknown as Element).descendants().find(e => e.className.includes(cls)) ?? null

describe('status bar and request status queue', () => {
  it('renders localized status codes, error messages, request status, fade-out, queue popover, and dismissal', () => {
    vi.useFakeTimers()
    const doc = makeDocument()
    const host = new Element('div', doc)
    const dismissed: string[] = []
    const bar = mountStatusBar(host as unknown as HTMLElement, { onDismiss: id => dismissed.push(id) })
    const line = () => childOf(bar.element, 'dsh-uml-viewer-status-text')!
    const req = () => childOf(bar.element, 'dsh-uml-viewer-request')!
    const more = () => childOf(bar.element, 'dsh-uml-viewer-request-more')!
    const list = () => childOf(bar.element, 'dsh-uml-viewer-request-list')

    expect(statusCodeText(ENGLISH_TEXT, { code: 'missing-file', path: 'x.edn' })).toContain('x.edn')
    bar.setStatus({ code: 'waiting-display' })
    expect(line().textContent).toContain('Waiting')
    bar.setMessage('boom')
    expect(bar.element.dataset.tone).toBe('error')
    expect(line().textContent).toBe('boom')
    bar.setMessage(null)

    const entries: RequestStatusEntry[] = [
      { id: 'r1', op: 'refresh-crap', target: { id: ':core', kind: 'component' }, state: 'running', reason: null, exitCode: null },
      { id: 'r2', op: 'refresh-mutate', target: { id: ':api', kind: 'class' }, state: 'failed', reason: 'failed', exitCode: 2 },
    ]
    bar.setRequests(entries)
    expect(req().dataset.state).toBe('failed')
    expect(more().hidden).toBe(false)

    more().fire('click')
    expect(list()).not.toBeNull()
    const dismissBtn = list()!.descendants().find(e => e.className.includes('dsh-uml-viewer-request-dismiss'))!
    dismissBtn.fire('click')
    expect(dismissed).toEqual(['r2'])

    doc.dispatchEvent(Object.assign(new Event('keydown', { cancelable: true }), { key: 'Escape', isComposing: false }))
    expect(list()).toBeNull()

    bar.setRequests([{ ...entries[0]!, state: 'done' }])
    expect(req().hidden).toBe(false)
    vi.advanceTimersByTime(10_000)
    expect(req().hidden).toBe(true)
    bar.dispose()
  })
})
