import { describe, expect, it } from 'vitest'
import {
  IR_PARAMETERS, QUALITY_REQUESTS, QUALITY_TARGET_LIMITS, defaultProposalName, parseIrRequest, parsePanelAction,
  parseProposalName, renderContextRequest, renderNewProposalRequest, renderOmitRequest, renderPanelRequest,
  validatePanelRequest, validateQualityTarget,
} from '../src/index.js'

const HEADER = 'UML viewer panel request:\n'
const REQ_ID = 'a1b2c3d4e5f60718293a4b5c6d7e8f90'

describe('quality & view panel requests', () => {
  it('validates and renders quality requests and targets with producer bounds', () => {
    expect(QUALITY_REQUESTS).toEqual(['refresh-crap', 'refresh-mutate', 'refresh-mutate-all'])
    expect(QUALITY_TARGET_LIMITS).toEqual({ files: 4096, pathBytes: 4096, eventBytes: 1024 * 1024 })
    expect(parsePanelAction({ action: 'quality-request', request: 'refresh-mutate', id: ':core', files: ['x'] }))
      .toEqual({ action: 'quality-request', request: 'refresh-mutate', id: ':core' })
    expect(() => parsePanelAction({ action: 'quality-request', request: 'refresh-dry', id: ':core' })).toThrow(/request/)
    const target = { id: ':core', kind: 'component' as const, files: ['src/core/a.ts', 'src/core/b.ts'] }
    expect(validateQualityTarget(target, 'quality target', ':core')).toEqual(target)
    expect(() => validateQualityTarget(target, 'quality target', ':api')).toThrow(/does not match/)
    expect(validateQualityTarget({ ...target, files: ['src/a.ts', 'src/é.ts'] }).files).toEqual(['src/a.ts', 'src/é.ts'])
    for (const [bad, err] of [
      [{ ...target, id: 'core' }, /keyword/], [{ ...target, kind: 'layer' }, /kind/], [{ ...target, files: [] }, /files/],
      [{ ...target, files: ['../outside.ts'] }, /relative/], [{ ...target, files: ['src\\a.ts'] }, /forward slashes/],
      [{ ...target, files: ['-rf'] }, /command option/], [{ ...target, files: ['src/a.ts', 'src/a.ts'] }, /duplicate/],
      [{ ...target, files: ['src/é.ts', 'src/a.ts'] }, /ascending/], [{ ...target, files: ['CON'] }, /device name/],
      [{ ...target, files: ['src/ab:c.ts'] }, /alternate data stream/],
    ] as const) expect(() => validateQualityTarget(bad)).toThrow(err)
    const req = { op: 'refresh-mutate-all' as const, target: { id: ':ir', kind: 'component' as const }, files: ['a b.rs', 'q"uote.rs'] }
    expect(validatePanelRequest(req)).toEqual(req)
    expect(renderPanelRequest(req))
      .toBe(`${HEADER}{:op :refresh-mutate-all :target {:id :ir :kind :component} :files ["a b.rs" "q\\"uote.rs"]}`)
  })

  it('validates and renders omit, context, and new-proposal view requests', () => {
    expect(renderOmitRequest({ target: { id: ':core.order', kind: 'class' }, context: { kind: 'real', edn: '{:context :real}' }, request: REQ_ID }))
      .toBe(`${HEADER}{:op :omit :target {:id :core.order :kind :class} :context {:context :real} :request "${REQ_ID}"}`)
    expect(renderContextRequest({ kind: 'proposal', proposalId: ':p-shop', name: '中文', edn: '{:context :proposal :name "中文" :proposal-id :p-shop}' }))
      .toBe(`${HEADER}{:op :context :context {:context :proposal :name "中文" :proposal-id :p-shop}}`)
    expect(renderNewProposalRequest({ name: 'Split "core" \\ io', request: REQ_ID }))
      .toBe(`${HEADER}{:op :new-proposal :name "Split \\"core\\" \\\\ io" :request "${REQ_ID}"}`)
    expect(parseProposalName('  拆分 core  ')).toBe('拆分 core')
    expect(defaultProposalName(new Date(2026, 10, 9, 14, 5, 6))).toBe('2026-11-09 14:05:06')
    for (const [bad, err] of [['', /empty/], ['a\nb', /one line/], ['x'.repeat(257), /256 bytes/]] as const) {
      expect(() => parseProposalName(bad)).toThrow(err)
    }
    expect(() => renderContextRequest({ kind: 'real', edn: '{:context :proposal}' })).toThrow(/\{:context :real/)
    expect(parsePanelAction({ action: 'omit', id: ':core.order' })).toEqual({ action: 'omit', id: ':core.order' })
    expect(parsePanelAction({ action: 'new-proposal', name: ' 拆分 ' })).toEqual({ action: 'new-proposal', name: '拆分' })
    expect(parseIrRequest({ policy: 'p.edn', request: REQ_ID })).toEqual({ policy: 'p.edn', request: REQ_ID })
    expect(() => parseIrRequest({ request: 'BAD' })).toThrow(/request id/)
    expect(IR_PARAMETERS.properties.request).toMatchObject({ type: 'string', pattern: '^[0-9a-f]{32}$' })
  })
})
