import { expect, it } from 'vitest'
import { registerCleanup, setupHost } from './harness.js'

registerCleanup()

const TARGETS: Record<string, Record<string, unknown>> = {
  'session-a': {
    ':core': { kind: 'component', files: ['src/from-resident/a.ts', 'src/from-resident/b.ts'] },
    ':core.order': { kind: 'class', files: ['src/from-resident/order.ts'] },
    ':api': { kind: 'class', files: ['src/from-resident/api.ts'] },
    ':nowhere': { error: 'no class or namespace component :nowhere in the shown diagram' },
    ':unsorted': { kind: 'component', files: ['src/b.ts', 'src/a.ts'] },
    ':escape': { kind: 'class', files: ['../outside.ts'] },
  },
  'session-b': { ':api': { kind: 'class', files: ['src/session-b/api.ts'] } },
}

it('resolves quality targets via resident, queues visible EDN requests in order, and refuses invalid/waiting targets', async () => {
  const s = await setupHost({ resident: id => ({ openWaiting: false, qualityTargets: TARGETS[id] ?? {} }) })
  const panel = await s.open('session-a')

  expect(await s.act('session-a', { action: 'quality-request', request: 'refresh-crap', id: ':core.order' }))
    .toEqual({ accepted: true, reason: null })
  expect(await s.act('session-a', { action: 'quality-request', request: 'refresh-mutate-all', id: ':core' }))
    .toEqual({ accepted: true, reason: null })
  expect(s.texts()).toEqual([
    'UML viewer panel request:\n{:op :refresh-crap :target {:id :core.order :kind :class} :files ["src/from-resident/order.ts"]}',
    'UML viewer panel request:\n{:op :refresh-mutate-all :target {:id :core :kind :component} :files ["src/from-resident/a.ts" "src/from-resident/b.ts"]}',
  ])
  expect(await panel.status(list => list.length === 2)).toMatchObject([
    { op: 'refresh-crap', state: 'queued', target: { id: ':core.order', kind: 'class' } },
    { op: 'refresh-mutate-all', state: 'queued', target: { id: ':core', kind: 'component' } },
  ])

  for (const [id, err] of [[':nowhere', /no class/], [':unsorted', /ascending/], [':escape', /relative/]] as const) {
    expect(await s.act('session-a', { action: 'quality-request', request: 'refresh-mutate', id }))
      .toMatchObject({ accepted: false, reason: expect.stringMatching(err) })
  }
  expect(s.admitted).toHaveLength(2)

  expect(await s.act('session-b', { action: 'quality-request', request: 'refresh-crap', id: ':api' }))
    .toEqual({ accepted: true, reason: null })
  expect(s.admitted[2]!.sessionId).toBe('session-b')
})

it('refuses requests when waiting for diagram, without sessionController, or when admission rejects', async () => {
  const waiting = await setupHost({ resident: { openWaiting: true, qualityTargets: TARGETS['session-a'] } })
  expect(await waiting.act('session-a', { action: 'quality-request', request: 'refresh-crap', id: ':core' }))
    .toMatchObject({ accepted: false, reason: expect.stringMatching(/no diagram/) })

  const noCtrl = await setupHost({ controller: false, resident: { openWaiting: false, qualityTargets: TARGETS['session-a'] } })
  expect(await noCtrl.act('session-a', { action: 'quality-request', request: 'refresh-crap', id: ':core' }))
    .toMatchObject({ accepted: false, reason: expect.stringMatching(/no sessionController/) })

  const s = await setupHost({ resident: { openWaiting: false, qualityTargets: TARGETS['session-a'] } })
  let release!: () => void
  const gate = new Promise<void>(r => { release = r })
  s.hold(async req => { if (req.content[0]!.text.includes(':core.order')) await gate })
  const first = s.act('session-a', { action: 'quality-request', request: 'refresh-crap', id: ':core.order' })
  const second = s.act('session-a', { action: 'quality-request', request: 'refresh-mutate', id: ':api' })
  release()
  expect(await Promise.all([first, second])).toEqual([{ accepted: true, reason: null }, { accepted: true, reason: null }])
  expect(s.texts().map(t => t.includes(':core.order') ? 'first' : 'second')).toEqual(['first', 'second'])

  s.hold(null)
  s.reject(() => new Error('busy'))
  expect(await s.act('session-a', { action: 'quality-request', request: 'refresh-crap', id: ':api' }))
    .toEqual({ accepted: false, reason: 'busy' })
})
