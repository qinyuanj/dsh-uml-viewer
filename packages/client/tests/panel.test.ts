import { describe, expect, it, vi } from 'vitest'
import type { PanelAck, PanelAction, PanelEvent } from '@dsh-uml-viewer/contracts'
import { PanelController } from '../src/panel.js'
import { fakeCanvas, LIGHT_TOKENS } from './fakes.js'
import { golden } from './frames.js'

function queue<T>() {
  const items: T[] = []
  let wake: ((r: IteratorResult<T>) => void) | null = null
  let done = false
  return {
    push(item: T) { if (wake) { const w = wake; wake = null; w({ value: item, done: false }) } else items.push(item) },
    end() { done = true; if (wake) { const w = wake; wake = null; w({ value: undefined as never, done: true }) } },
    async *[Symbol.asyncIterator]() {
      for (;;) {
        if (items.length) { yield items.shift()!; continue }
        if (done) return
        const next = await new Promise<IteratorResult<T>>(r => { wake = r })
        if (next.done) return
        yield next.value
      }
    },
  }
}

const settle = () => new Promise(resolve => setImmediate(resolve))

describe('PanelController', () => {
  it('connects, paints streamed frames, handles zoom/fit/search/declutter/breadcrumbs/keys, and closes cleanly', async () => {
    const stream = queue<PanelEvent>()
    const actions: PanelAction[] = []
    const closed = vi.fn(async () => ({ closed: true }))
    const canvas = fakeCanvas({ tokens: LIGHT_TOKENS, width: 800, height: 600 })
    const ctrl = new PanelController({
      canvas,
      api: {
        watch: () => stream,
        action: async (_s: string, a: PanelAction): Promise<PanelAck> => { actions.push(a); return { accepted: true, reason: null } },
        close: closed,
      },
    })
    void ctrl.open('session-a')

    const frame = golden('root')
    stream.push({ kind: 'ready', actions: ['open', 'display', 'search', 'declutter'] })
    stream.push({ kind: 'state', state: {
      schema: 'dsh-uml-viewer/session-state', version: 1, diagram: 'diagram.edn', context: { kind: 'real', edn: '{:context :real}' },
      focus: [], proposalId: null, openLayer: null, declutter: ':full', camera: frame.camera, selected: '{:kind :class :id :core}', detail: null,
    }, breadcrumbs: [{ id: null, name: 'Shop' }, { id: ':core', name: 'core' }], status: null, proposals: [{ id: ':p1', name: 'P1' }] })
    stream.push({ kind: 'frame', seq: 1, frame })
    await settle()

    expect(ctrl.current.frame).not.toBeNull()
    expect(ctrl.current.breadcrumbs).toHaveLength(2)
    expect(ctrl.current.proposals).toEqual([{ id: ':p1', name: 'P1' }])

    ctrl.fit()
    ctrl.zoomAt(1.2, 400, 300)
    ctrl.openSearch()
    ctrl.setSearchQuery('core')
    stream.push({ kind: 'search', query: 'core', results: [{ id: ':core', name: 'Core', ns: 'core', label: 'core' }] })
    await settle()
    expect(ctrl.current.search.results).toHaveLength(1)
    ctrl.activateSearch()
    ctrl.closeSearch()
    expect(ctrl.current.search.active).toBe(false)

    await ctrl.cycleDeclutter(1)
    expect(actions.some(a => a.action === 'declutter')).toBe(true)
    await ctrl.backTo(null)
    expect(actions.some(a => a.action === 'back' && a.target === null)).toBe(true)

    expect(ctrl.key('f', { control: true })).toBe(true)
    expect(ctrl.current.search.active).toBe(true)
    expect(ctrl.key('Escape')).toBe(true)
    expect(ctrl.current.search.active).toBe(false)

    await ctrl.close()
    expect(closed).toHaveBeenCalledTimes(1)
    ctrl.detach()
  })

  it('tracks refused, failed, and request-status stream events', async () => {
    const stream = queue<PanelEvent>()
    const ctrl = new PanelController({
      canvas: fakeCanvas({ tokens: LIGHT_TOKENS }),
      api: { watch: () => stream, action: async () => ({ accepted: true, reason: null }) },
    })
    void ctrl.open('session-a')
    stream.push({ kind: 'request-status', requests: [
      { id: 'r1', op: 'refresh-crap', target: { id: ':core', kind: 'class' }, state: 'queued', reason: null, exitCode: null },
    ] })
    stream.push({ kind: 'refused', reason: 'read-only' })
    await settle()
    expect(ctrl.current.requests).toHaveLength(1)
    expect(ctrl.current.kind).toBe('refused')
    expect(ctrl.current.reason).toBe('read-only')
    stream.push({ kind: 'failed', reason: 'resident exited' })
    await settle()
    expect(ctrl.current.kind).toBe('failed')
    expect(ctrl.current.reason).toBe('resident exited')
    expect(ctrl.current.actions).toEqual([])
    ctrl.detach()
  })
})
