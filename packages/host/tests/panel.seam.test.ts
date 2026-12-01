import { createHash } from 'node:crypto'
import { readFile, writeFile } from 'node:fs/promises'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { expect, it } from 'vitest'
import { PANEL_FONT_PATH, UML_VIEWER_REMOTE, parsePanelEvent } from '@dsh-uml-viewer/contracts'
import { registerCleanup, setupHost, trackController, until } from './harness.js'

registerCleanup()

it('mounts Remote descriptors and packaged Sarasa font route, including late-arriving services', async () => {
  const s = await setupHost({ late: true })
  expect(s.contributions).toHaveLength(0)
  expect(s.routes).toHaveLength(0)
  s.ctx.provide('typert', s.services.typert)
  s.ctx.provide('webServer', s.services.webServer)
  await until(() => s.contributions.length === 1 && s.routes.length === 1)
  const registered = s.contributions[0] as { package: string; face: string; invocations: { id: string }[] }
  expect(registered).toMatchObject({ package: 'dsh-uml-viewer', face: 'host' })
  expect(registered.invocations.map(d => d.id)).toEqual(UML_VIEWER_REMOTE.descriptors.map(d => d.id))

  const fontRoute = s.routes.find(r => r.path === PANEL_FONT_PATH)!
  const response = await fontRoute.resource!(new Request(`http://local${PANEL_FONT_PATH}`))
  expect(response.status).toBe(200)
  expect(response.headers.get('content-type')).toBe('font/ttf')
  const served = Buffer.from(await response.arrayBuffer())
  const disk = await readFile(fileURLToPath(new URL('../../../fonts/SarasaMonoSC-Regular.ttf', import.meta.url)))
  expect(createHash('sha256').update(served).digest('hex')).toBe(createHash('sha256').update(disk).digest('hex'))
})

it('gates uml_display behind a successful uml_ir per session, updates the panel, and restores proposal context', async () => {
  const s = await setupHost()
  expect(await s.tool('uml_display', {}, 'session-a')).toMatchObject({ status: 'refused', validResult: false, reason: expect.stringMatching(/successful uml_ir/i) })
  expect(s.spawnCount()).toBe(0)

  const panel = await s.open('session-a')
  expect(s.prompts['session-a']!.sections.map(sec => sec.name)).toContain('dsh-uml-viewer:companion-rules')
  expect(s.prompts['session-b']!.sections).toEqual([])
  await until(() => panel.events.some(e => e.kind === 'frame'))
  for (const ev of panel.events) expect(parsePanelEvent(ev)).toEqual(ev)

  expect(await s.tool('uml_ir', {}, 'session-a')).toMatchObject({ validResult: true })
  expect(await s.tool('uml_display', {}, 'session-a')).toMatchObject({ status: 'ok', validResult: true, target: null })
  expect(await s.tool('uml_display', {}, 'session-b')).toMatchObject({ status: 'refused', validResult: false })

  await panel.close()
  expect(s.prompts['session-a']!.sections).toEqual([])
})

it('refuses read-only watch stream, handles stale proposal fallback, and passes DSH language to resident', async () => {
  const ro = await setupHost({ mode: 'read-only' })
  const ctrl = trackController()
  const iter = ro.viewer().watch(ro.agents['session-a']!, ctrl.signal)[Symbol.asyncIterator]()
  expect((await iter.next()).value).toMatchObject({ kind: 'refused', reason: expect.stringMatching(/read-only/) })
  expect(ro.spawnCount()).toBe(0)

  const s = await setupHost({ resident: { contextError: 'proposal gone' } })
  const panel = await s.open('session-a', { holderId: 'h1', language: 'en' })
  expect(await s.tool('uml_ir', {}, 'session-a')).toMatchObject({ validResult: true })
  await s.act('session-a', { action: 'context', proposalId: ':p-old' })
  await writeFile(path.join(s.projects['session-a']!, 'resident.json'),
    JSON.stringify({ framePath: fileURLToPath(new URL('../../../crates/frame/tests/fixtures/frames/root.frame.json', import.meta.url)), contextError: 'missing' }))
  const sent = await s.actionsLog('session-a')
  expect(sent.find(a => a.action === 'open')).toMatchObject({ language: 'en' })
  await panel.close()
})
