import { writeFile } from 'node:fs/promises'
import path from 'node:path'
import { expect, it } from 'vitest'
import { QUALITY_FIXTURE, registerCleanup, setupHost } from './harness.js'

registerCleanup()

const requestIdOf = (text: string): string => {
  const m = /:request "([0-9a-f]+)"\}$/.exec(text)
  expect(m, text).not.toBeNull()
  return m![1]!
}

it('queues omit, context, and new-proposal view requests and grants single-use uml_ir after failed quality', async () => {
  const s = await setupHost({ binary: QUALITY_FIXTURE, quality: { exitCode: 1, validResult: false }, resident: { openWaiting: false } })
  await s.open('session-a')

  expect(await s.act('session-a', { action: 'omit', id: ':core' })).toEqual({ accepted: true, reason: null })
  expect(await s.act('session-a', { action: 'new-proposal', name: 'Split core' })).toEqual({ accepted: true, reason: null })
  expect(await s.act('session-a', { action: 'context', proposalId: null })).toEqual({ accepted: true, reason: null })

  const [omitText, propText, ctxText] = s.texts()
  expect(omitText).toMatch(/\{:op :omit :target \{:id :core :kind :class\} :context \{:context :real\} :request "[0-9a-f]{32}"\}/)
  expect(propText).toMatch(/\{:op :new-proposal :name "Split core" :request "[0-9a-f]{32}"\}/)
  expect(ctxText).toBe('UML viewer panel request:\n{:op :context :context {:context :real}}')

  const omitId = requestIdOf(omitText!)
  expect(await s.tool('uml_crap', {}, 'session-a')).toMatchObject({ validResult: false })
  expect(await s.tool('uml_ir', {}, 'session-a')).toMatchObject({ status: 'refused', validResult: false })
  expect(await s.tool('uml_ir', { request: omitId }, 'session-b')).toMatchObject({ status: 'refused', reason: expect.stringMatching(/not sent to this session/) })
  expect(await s.tool('uml_ir', { request: omitId }, 'session-a')).toMatchObject({ status: 'ok', validResult: true })
  expect(await s.tool('uml_display', {}, 'session-a')).toMatchObject({ status: 'ok', validResult: true, target: { id: ':core', kind: 'class' } })
  expect(await s.tool('uml_display', {}, 'session-a')).toMatchObject({ status: 'ok', validResult: true, target: null })
  expect(await s.tool('uml_ir', { request: omitId }, 'session-a')).toMatchObject({ status: 'refused', reason: expect.stringMatching(/already used/) })
})

it('refuses unknown/waiting omit targets, failed context switches, and revokes grants on admission failure', async () => {
  const waiting = await setupHost({ binary: QUALITY_FIXTURE, resident: { openWaiting: true } })
  expect(await waiting.act('session-a', { action: 'omit', id: ':core' }))
    .toMatchObject({ accepted: false, reason: expect.stringMatching(/no diagram/) })

  const s = await setupHost({ binary: QUALITY_FIXTURE, resident: { openWaiting: false, unknownProposals: [':p-missing'] } })
  expect(await s.act('session-a', { action: 'omit', id: ':missing' }))
    .toMatchObject({ accepted: false, reason: expect.stringMatching(/no class or namespace component/) })
  expect(await s.act('session-a', { action: 'context', proposalId: ':p-missing' }))
    .toEqual({ accepted: false, reason: 'unknown proposal :p-missing' })

  let captured = ''
  s.reject(req => { captured = req.content[0]!.text; return new Error('rejected') })
  expect(await s.act('session-a', { action: 'new-proposal', name: 'Dropped' })).toEqual({ accepted: false, reason: 'rejected' })
  await writeFile(path.join(s.projects['session-a']!, 'quality-binary.json'), JSON.stringify({ exitCode: 1, validResult: false }))
  await s.tool('uml_crap', {}, 'session-a')
  expect(await s.tool('uml_ir', { request: requestIdOf(captured) }, 'session-a'))
    .toMatchObject({ status: 'refused', reason: expect.stringMatching(/unknown or was already used/) })
})
