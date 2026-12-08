import { writeFile } from 'node:fs/promises'
import path from 'node:path'
import { expect, it } from 'vitest'
import { QUALITY_FIXTURE, registerCleanup, setupHost } from './harness.js'

registerCleanup()

const TARGETS: Record<string, Record<string, unknown>> = {
  'session-a': { ':core': { kind: 'component', files: ['src/core/order.ts'] }, ':api': { kind: 'class', files: ['src/api.ts'] } },
  'session-b': { ':api': { kind: 'class', files: ['src/session-b/api.ts'] } },
}

it('tracks queued -> running -> done/failed transitions, dismissal, and turn-end abandonment', async () => {
  const s = await setupHost({
    binary: QUALITY_FIXTURE, quality: { exitCode: 0 },
    resident: id => ({ openWaiting: false, qualityTargets: TARGETS[id] ?? {} }),
  })
  const panel = await s.open('session-a')

  expect(await s.act('session-a', { action: 'quality-request', request: 'refresh-crap', id: ':core' })).toEqual({ accepted: true, reason: null })
  const [first] = await panel.status(list => list.length === 1 && list[0]!.state === 'queued')
  expect(first).toMatchObject({ op: 'refresh-crap', state: 'queued', target: { id: ':core', kind: 'component' } })

  expect(await s.act('session-a', { action: 'dismiss-request', id: first!.id })).toMatchObject({ accepted: false })
  await s.tool('uml_crap', {}, 'session-a')
  await s.tool('uml_ir', {}, 'session-a')
  await s.tool('uml_display', {}, 'session-a')
  expect(await panel.status(list => list[0]?.state === 'done')).toMatchObject([{ id: first!.id, state: 'done' }])
  expect(await s.act('session-a', { action: 'dismiss-request', id: first!.id })).toEqual({ accepted: true, reason: null })
  expect(await panel.status(list => list.length === 0)).toEqual([])

  await writeFile(path.join(s.projects['session-a']!, 'quality-binary.json'), JSON.stringify({ exitCode: 2, validResult: false, stderr: 'failed\n' }))
  await s.act('session-a', { action: 'quality-request', request: 'refresh-mutate', id: ':api' })
  await s.tool('uml_mutate', { targets: ['src/api.ts'] }, 'session-a')
  const [failed] = await panel.status(list => list[0]?.state === 'failed')
  expect(failed).toMatchObject({ state: 'failed', exitCode: 2, reason: expect.stringMatching(/failed/) })
  await s.act('session-a', { action: 'dismiss-request', id: failed!.id })

  await s.act('session-a', { action: 'quality-request', request: 'refresh-crap', id: ':core' })
  const prompt = s.admitted.at(-1)!
  s.appendEvent('session-a', { type: 'turn/start', seq: 1, time: 0, data: { turn: 1 } })
  s.appendEvent('session-a', { type: 'user/message', seq: 2, time: 0, data: { source: { kind: 'user', rpcId: prompt.requestId } } })
  s.appendEvent('session-a', { type: 'turn/end', seq: 3, time: 0, data: { turn: 1 } })
  expect(await panel.status(list => list[0]?.state === 'failed')).toMatchObject([
    { state: 'failed', reason: expect.stringMatching(/ended this turn without completing/) },
  ])
})
