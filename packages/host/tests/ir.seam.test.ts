import { lstat, mkdir, readdir, readFile, utimes, writeFile } from 'node:fs/promises'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { expect, it } from 'vitest'
import { localSubprocess, registerCleanup, setupHost } from './harness.js'

registerCleanup()

async function legacySnapshot(dir: string): Promise<unknown[]> {
  const rows: unknown[] = []
  const visit = async (file: string) => {
    const info = await lstat(file, { bigint: true })
    rows.push({ path: path.relative(dir, file), mtime: String(info.mtimeNs),
      bytes: info.isDirectory() ? null : (await readFile(file)).toString('hex') })
    if (info.isDirectory()) for (const name of (await readdir(file)).sort()) await visit(path.join(file, name))
  }
  await visit(dir)
  return rows
}

it('generates IR in the session cwd, selects default policy, and preserves legacy .uml-viewer bytes', async () => {
  const s = await setupHost({ sessions: ['session-1'] })
  const root = s.projects['session-1']!
  const legacy = path.join(root, '.uml-viewer')
  await mkdir(legacy, { recursive: true })
  await writeFile(path.join(legacy, 'old.json'), 'old\n')
  const stamp = new Date('2001-01-01T00:00:00Z')
  await utimes(path.join(legacy, 'old.json'), stamp, stamp)
  const before = await legacySnapshot(legacy)

  expect(await s.tool('uml_ir', {}, 'session-1')).toMatchObject({ version: 1, operation: 'ir', projectRoot: root, exitCode: 0, validResult: true, status: 'ok' })
  expect(JSON.parse(await readFile(path.join(root, 'invocation.json'), 'utf8')).args).toEqual(['ir', '--policy', 'examples/sample.policy.edn'])
  expect(await s.tool('uml_ir', { policy: 'examples/a & b.policy.edn', output: 'path with spaces.edn' }, 'session-1')).toMatchObject({ status: 'ok' })
  expect(await readFile(path.join(root, 'diagram.edn'), 'utf8')).toBe('{:classes []}\n')
  await s.fiber.dispose()
  expect(s.definitions.has('uml_ir')).toBe(false)
  expect(await legacySnapshot(legacy)).toEqual(before)
})

it('reports nonzero exits, signal terminations, and broken diagnostic readers without losing exit codes', async () => {
  const s = await setupHost({ sessions: ['session-1'] })
  const root = s.projects['session-1']!
  await writeFile(path.join(root, 'fake-binary.json'), JSON.stringify({ exitCode: 3, stderr: 'bad policy\n' }))
  expect(await s.tool('uml_ir', {}, 'session-1')).toMatchObject({ exitCode: 3, validResult: false, status: 'error', stderr: 'bad policy\n' })

  s.services.subprocess.spawn = spec => {
    const child = localSubprocess(spec)
    return { ...child, done: child.done.then(() => ({ exitCode: 0, signal: 'SIGBREAK' })) }
  }
  expect(await s.tool('uml_ir', {}, 'session-1')).toMatchObject({ validResult: false, status: 'error', reason: expect.stringMatching(/SIGBREAK/) })

  await writeFile(path.join(root, 'fake-binary.json'), JSON.stringify({ exitCode: 1 }))
  s.services.subprocess.spawn = spec => {
    const child = localSubprocess(spec)
    return { ...child, collected: { stdout: { readFrom: () => { throw new Error('broken') } }, stderr: child.collected.stderr } }
  }
  expect(await s.tool('uml_ir', {}, 'session-1')).toMatchObject({ exitCode: 1, validResult: false, status: 'error', reason: expect.stringMatching(/reader/) })
})

it('enforces read-only refusal, workspace-write confinement, path boundaries, and policy-change checks', async () => {
  const ro = await setupHost({ mode: 'read-only', sessions: ['session-1'] })
  expect(await ro.tool('uml_ir', {}, 'session-1')).toMatchObject({ exitCode: null, validResult: false, status: 'refused', reason: expect.stringMatching(/read-only/) })
  await expect(readFile(path.join(ro.projects['session-1']!, 'invocation.json'))).rejects.toMatchObject({ code: 'ENOENT' })

  const ww = await setupHost({ mode: 'workspace-write', sessions: ['session-1'] })
  ww.services.sandbox!.confine = async argv => ({
    argv: [process.execPath, fileURLToPath(new URL('./confinement.mjs', import.meta.url)), ...argv], enforcement: 'partial',
  })
  expect(await ww.tool('uml_ir', {}, 'session-1')).toMatchObject({ status: 'ok', validResult: true })
  expect(JSON.parse(await readFile(path.join(ww.projects['session-1']!, 'confined.json'), 'utf8'))[0]).toBe(process.execPath)

  for (const policy of ['../other.policy.edn', 'C:/other/policy.edn', 'a//b.edn']) {
    expect(await ww.tool('uml_ir', { policy }, 'session-1')).toMatchObject({ status: 'refused', reason: expect.stringMatching(/relative path inside/i) })
  }

  ww.services.workingDirectory.ensure = async () => {
    ww.setMode('read-only')
    return ww.projects['session-1']!
  }
  expect(await ww.tool('uml_ir', {}, 'session-1')).toMatchObject({ status: 'refused', reason: expect.stringMatching(/policy changed/i) })

  ww.setMode('workspace-write')
  ww.services.workingDirectory.ensure = async () => ww.projects['session-1']!
  ww.services.sandbox!.confine = async () => { throw new Error('No confinement provider') }
  expect(await ww.tool('uml_ir', {}, 'session-1')).toMatchObject({ exitCode: null, validResult: false, reason: expect.stringMatching(/confinement/i) })
})
