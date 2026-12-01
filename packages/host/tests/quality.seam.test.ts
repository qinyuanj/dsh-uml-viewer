import { readFile, writeFile } from 'node:fs/promises'
import path from 'node:path'
import { expect, it } from 'vitest'
import { localSubprocess, QUALITY_FIXTURE, registerCleanup, setupHost } from './harness.js'

registerCleanup()

async function events(root: string): Promise<{ event: string; argv: string[]; cwd: string }[]> {
  return (await readFile(path.join(root, 'quality-events.jsonl'), 'utf8')).trim().split('\n').map(l => JSON.parse(l))
}

it('runs crap, mutate (with --copy / --mutate-all) and dry, returning version-1 records', async () => {
  const s = await setupHost({ binary: QUALITY_FIXTURE, quality: {} })
  expect(await s.tool('uml_crap', {})).toEqual({
    version: 1, operation: 'crap', projectRoot: s.projects['session-a'], exitCode: 0,
    validResult: true, crapScope: 'whole-tree', configured: false, tool: 'crapper', reason: null,
  })
  expect(await s.tool('uml_mutate', { targets: ['src/a.rs', 'src/b.rs'], mutateAll: true, copy: ['../contracts'] }))
    .toMatchObject({ operation: 'mutate', validResult: true, tool: 'mutator' })
  expect(await s.tool('uml_dry', {})).toMatchObject({ operation: 'dry', validResult: true, tool: 'dryer' })
  const starts = (await events(s.projects['session-a']!)).filter(e => e.event === 'start').map(e => e.argv)
  expect(starts[1]).toEqual(['quality', 'mutate', '--mutate-all', '--copy', '../contracts', 'src/a.rs', 'src/b.rs'])
})

it('serializes quality and IR calls within a session while allowing concurrent sessions', async () => {
  const s = await setupHost({ binary: QUALITY_FIXTURE, quality: { delay: 60 } })
  const [a, b, ir] = await Promise.all([
    s.tool('uml_crap', {}, 'session-a'),
    s.tool('uml_dry', {}, 'session-a'),
    s.tool('uml_ir', {}, 'session-a'),
  ])
  expect([a.validResult, b.validResult, ir.validResult]).toEqual([true, true, true])
  const log = (await events(s.projects['session-a']!)).map(e => e.event)
  expect(log).toEqual(['start', 'end', 'start', 'end'])
})

it('gates uml_ir after failed quality calls until a later quality call succeeds, scoped per session', async () => {
  const s = await setupHost({ binary: QUALITY_FIXTURE, quality: { exitCode: 1, validResult: false, stderr: 'boom\nline2\n' } })
  const failed = await s.tool('uml_crap', {}, 'session-a')
  expect(failed).toMatchObject({ validResult: false, exitCode: 1, reason: expect.stringMatching(/boom/) })
  expect(await s.tool('uml_ir', {}, 'session-a')).toMatchObject({ status: 'refused', validResult: false, reason: expect.stringMatching(/latest quality call.*failed/i) })
  expect(await s.tool('uml_ir', {}, 'session-b')).toMatchObject({ status: 'ok', validResult: true })

  await writeFile(path.join(s.projects['session-a']!, 'quality-binary.json'), JSON.stringify({ exitCode: 0, validResult: true }))
  expect(await s.tool('uml_crap', {}, 'session-a')).toMatchObject({ validResult: true })
  expect(await s.tool('uml_ir', {}, 'session-a')).toMatchObject({ status: 'ok', validResult: true })
})

it('refuses read-only, invalid arguments, mismatched records, and signal-terminated quality runs', async () => {
  const ro = await setupHost({ binary: QUALITY_FIXTURE, mode: 'read-only', quality: {} })
  expect(await ro.tool('uml_crap', {})).toMatchObject({ exitCode: null, validResult: false, reason: expect.stringMatching(/read-only/) })
  expect(ro.spawnCount()).toBe(0)

  const s = await setupHost({ binary: QUALITY_FIXTURE, quality: {} })
  expect(await s.tool('uml_mutate', { targets: [] })).toMatchObject({ validResult: false, reason: expect.stringMatching(/at least one/) })
  expect(await s.tool('uml_mutate', { targets: ['../outside.rs'] })).toMatchObject({ validResult: false, reason: expect.stringMatching(/relative/) })

  await writeFile(path.join(s.projects['session-a']!, 'quality-binary.json'), JSON.stringify({
    stdout: `${JSON.stringify({ version: 1, operation: 'dry', projectRoot: s.projects['session-a'], exitCode: 0, validResult: true, crapScope: null, configured: false, tool: 'dryer', reason: null })}\n`,
  }))
  expect(await s.tool('uml_crap', {})).toMatchObject({ validResult: false, reason: expect.stringMatching(/returned a record for dry/) })

  await writeFile(path.join(s.projects['session-a']!, 'quality-binary.json'), JSON.stringify({}))
  s.services.subprocess.spawn = spec => {
    const child = localSubprocess(spec)
    return { ...child, done: child.done.then(() => ({ exitCode: 0, signal: 'SIGBREAK' })) }
  }
  expect(await s.tool('uml_crap', {})).toMatchObject({ validResult: false, reason: expect.stringMatching(/SIGBREAK/) })
})
