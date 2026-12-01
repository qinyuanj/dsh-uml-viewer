import { readFileSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'
import {
  DISPLAY_RESULT_SCHEMA, PANEL_FONT_PATH, REMOTE_SERVICE, UML_VIEWER_REMOTE, parseDisplayRequest,
  parsePanelAction, parsePanelEvent, validateDisplayResult,
} from '../src/index.js'

const frames = path.resolve(fileURLToPath(new URL('../../../crates/frame/tests/fixtures/frames', import.meta.url)))
const root = JSON.parse(readFileSync(path.join(frames, 'root.frame.json'), 'utf8')) as unknown

describe('panel Remote descriptors and messages', () => {
  it('declares agent-scoped watch/action/close descriptors with strict codecs', () => {
    const descriptors = UML_VIEWER_REMOTE.descriptors
    expect(UML_VIEWER_REMOTE.package).toBe('dsh-uml-viewer')
    expect(descriptors.map(d => d.method).sort()).toEqual(['action', 'close', 'closeOwned', 'watch', 'watchOwned'])
    expect(new Set(descriptors.map(d => d.id)).size).toBe(descriptors.length)
    expect(PANEL_FONT_PATH).toBe('/dsh-uml-viewer/font/SarasaMonoSC-Regular.ttf')
    for (const d of descriptors) {
      expect(d.service).toBe(REMOTE_SERVICE)
      expect(d.scope).toEqual({ context: 'agent', wire: 'agentId' })
      expect(d.parameters[0]!.codec.typeSymbol).toBe('@deepseek-ai/dsh-session/types#SessionId')
    }
    const watchOwned = descriptors.find(d => d.method === 'watchOwned')!
    expect(watchOwned.mode).toBe('stream')
    expect(watchOwned.cancellation).toEqual({ parameter: 'signal' })
    expect(watchOwned.parameters.map(p => [p.wire, p.source])).toEqual([['agentId', 'lookup'], ['owner', 'json'], ['language', 'json']])
    const owner = watchOwned.parameters[1]!.codec.create()
    expect(owner.parse({ pageId: 'p', holderId: 'h', sessionId: 'x' })).toEqual({ pageId: 'p', holderId: 'h' })
    expect(() => owner.parse({ pageId: '../p', holderId: 'h' })).toThrow(/owner/)
    const lang = watchOwned.parameters[2]!.codec.create()
    expect([lang.parse('zh-CN'), lang.parse(undefined), lang.parse(null)]).toEqual(['zh-CN', null, null])
    expect(() => lang.parse('zh;rm -rf')).toThrow(/language/)
    const close = descriptors.find(d => d.method === 'close')!.result.create()
    expect(close.parse({ closed: true })).toEqual({ closed: true })
    expect(() => close.parse({ closed: 'yes' })).toThrow(/closed/)
  })

  it('parses valid panel events and rejects malformed ones', () => {
    const req = { id: 'g-1', op: 'refresh-crap', target: { id: ':core.order', kind: 'class' }, state: 'queued', reason: null, exitCode: null }
    const events = [
      { kind: 'ready', actions: ['open', 'display'] },
      { kind: 'frame', seq: 2, frame: root },
      { kind: 'context', context: { kind: 'proposal', proposalId: ':p-shop', name: 'P', edn: '{:context :proposal}' } },
      { kind: 'state', state: { schema: 'dsh-uml-viewer/session-state', version: 1, diagram: null, context: null,
        focus: [], proposalId: null, openLayer: null, declutter: null, camera: { x: 0, y: 0, zoom: 1 }, selected: null, detail: null },
        breadcrumbs: [{ id: null, name: 'Shop' }], status: { code: 'missing-file', path: 'diagram.edn' }, proposals: [{ id: ':p', name: 'P' }] },
      { kind: 'search', query: 'a', results: [] },
      { kind: 'refused', reason: 'read-only' },
      { kind: 'failed', reason: 'exited 3' },
      { kind: 'request-status', requests: [req, { id: 'g-2', op: 'refresh-mutate', target: null, state: 'failed', reason: 'no :x', exitCode: 2 }] },
    ]
    for (const e of events) expect(parsePanelEvent(e)).toEqual(e)
    for (const [bad, msg] of [
      [{ kind: 'paint' }, /kind/],
      [null, /object/],
      [{ kind: 'refused' }, /reason/],
      [{ kind: 'request-status', requests: [{ ...req, op: 'bad' }] }, /op/],
      [{ kind: 'request-status', requests: [{ ...req, state: 'failed', reason: null }] }, /reason/],
      [{ kind: 'request-status', requests: [req, req] }, /duplicate/],
    ] as const) expect(() => parsePanelEvent(bad)).toThrow(msg)
  })

  it('parses valid panel actions and rejects malformed ones', () => {
    const actions = [
      { action: 'viewport', viewport: { width: 800, height: 600 } }, { action: 'camera', x: 1, y: 2, zoom: 0.5 },
      { action: 'display', path: 'diagram.edn' }, { action: 'reload' }, { action: 'back', target: ':core' },
      { action: 'namespace-tree' }, { action: 'declutter', mode: 'triangles' }, { action: 'save' },
      { action: 'drill-in', id: ':core' }, { action: 'select', at: [3, 4] }, { action: 'search', query: 'g' },
      { action: 'locate', id: ':ir.graph' }, { action: 'context', proposalId: null },
      { action: 'language', language: 'en' }, { action: 'dismiss-request', id: 'req-1' },
    ]
    for (const a of actions) expect(parsePanelAction(a)).toEqual(a)
    for (const [bad, msg] of [
      [{ action: 'shell' }, /action/], [{ action: 'display', path: '../x.edn' }, /relative/],
      [{ action: 'viewport', viewport: { width: 'big', height: 1 } }, /width/],
      [{ action: 'declutter', mode: 'sideways' }, /declutter mode/],
      [{ action: 'language', language: 'en\n' }, /language/],
      [{ action: 'dismiss-request', id: 'a b' }, /id/],
    ] as const) expect(() => parsePanelAction(bad)).toThrow(msg)
  })
})

describe('uml_display contract', () => {
  it('validates display requests and version-1 records', () => {
    expect(parseDisplayRequest({})).toEqual({})
    expect(parseDisplayRequest({ path: 'examples/a b.edn' })).toEqual({ path: 'examples/a b.edn' })
    expect(() => parseDisplayRequest({ path: '../x.edn' })).toThrow(/relative/)
    const record = { version: 1, operation: 'display', projectRoot: 'D:/p', path: 'diagram.edn', exitCode: null,
      validResult: true, crapScope: null, configured: false, tool: 'uml-viewer', status: 'ok', reason: null,
      target: { id: ':core', kind: 'component' } }
    expect(validateDisplayResult(record)).toEqual(record)
    expect(DISPLAY_RESULT_SCHEMA.required).toContain('target')
    expect(() => validateDisplayResult({ ...record, status: 'applied' })).toThrow(/status/)
    expect(() => validateDisplayResult({ ...record, target: { id: ':core', kind: 'layer' } })).toThrow(/kind/)
  })
})
