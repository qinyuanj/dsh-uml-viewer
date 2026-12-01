import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { parseQualityResult, parseQualityToolRequest, validateQualityToolResult } from '../src/index.js'

const samples = readFileSync(new URL('../../../fixtures/quality/records.jsonl', import.meta.url), 'utf8').split('\n').filter(Boolean)

describe('quality contracts', () => {
  it('validates committed quality result lines and rejects malformed records', () => {
    expect(samples.length).toBeGreaterThanOrEqual(4)
    for (const line of samples) expect(parseQualityResult(line)).toEqual(JSON.parse(line))
    const base = JSON.parse(samples[0]!)
    for (const bad of [
      { ...base, operation: 'ir' }, { ...base, version: 2 }, { ...base, exitCode: null },
      { ...base, extra: 1 }, { ...base, reason: 'x', validResult: true }, { ...base, operation: 'mutate', crapScope: 'targets' },
    ]) expect(() => parseQualityResult(JSON.stringify(bad))).toThrow()
    const { reason: _, ...missing } = base
    expect(() => parseQualityResult(JSON.stringify(missing))).toThrow(/reason/)
    expect(validateQualityToolResult({ ...base, exitCode: null, validResult: false, reason: 'refused' }, base.operation)).toMatchObject({ validResult: false })
    expect(() => validateQualityToolResult(base, 'mutate')).toThrow(/must be mutate/)
  })

  it('translates quality tool requests into argv and enforces path/copy rules', () => {
    expect(parseQualityToolRequest('crap', {})).toEqual([])
    expect(parseQualityToolRequest('crap', { targets: ['src/a.rs'] })).toEqual(['src/a.rs'])
    expect(parseQualityToolRequest('dry', {})).toEqual([])
    expect(parseQualityToolRequest('mutate', { targets: ['src/a.rs', 'src/b.rs'], copy: ['..\\contracts'], mutateAll: true }))
      .toEqual(['--mutate-all', '--copy', '../contracts', 'src/a.rs', 'src/b.rs'])
    for (const [op, arg, err] of [
      ['mutate', { targets: [] }, /at least one/],
      ['mutate', { targets: ['../outside.rs'] }, /inside/],
      ['mutate', { targets: ['--mutate-all'] }, /option/],
      ['mutate', { targets: ['a.rs'], root: '/elsewhere' }, /Unknown/],
      ['crap', { mutateAll: true }, /Unknown/],
      ['dry', { targets: [] }, /Unknown/],
      ['mutate', { targets: ['src/a.rs'], copy: '../contracts' }, /copy must be an array/],
    ] as const) expect(() => parseQualityToolRequest(op, arg)).toThrow(err)
    for (const [bad, err] of [
      ['..', /copy\[0\]/], ['../../outside', /copy\[0\]/], ['C:/outside', /copy\[0\]/], ['../contracts/', /copy\[0\]/],
      ['../contracts/ab:c.ts', /alternate data stream/], ['../CON', /device name/], ['../contracts/x.', /dot or a space/],
      ['../contracts/\u0001b', /control characters/],
    ] as const) expect(() => parseQualityToolRequest('mutate', { targets: ['src/a.rs'], copy: [bad] })).toThrow(err)
  })
})
