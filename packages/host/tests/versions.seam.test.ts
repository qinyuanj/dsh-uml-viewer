import { Context } from '@deepseek-ai/cordis'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { closeSync, existsSync, openSync } from 'node:fs'
import { copyFile, mkdir, readdir, readFile, utimes, writeFile } from 'node:fs/promises'
import path from 'node:path'
import { pathToFileURL } from 'node:url'
import { afterEach, expect, it, vi } from 'vitest'
import type { PanelAction, PanelEvent } from '@dsh-uml-viewer/contracts'
import { SUPPORTED_TARGETS, currentTarget } from '../src/binary.js'
import type { Agent, HostServices, SpawnSpec } from '../src/dsh.js'
import * as plugin from '../src/index.js'
import { cleanupVersions, pinVersion } from '../src/versions.js'
import type { ViewerService } from '../src/viewer.js'
import { GOLDEN_FRAME, makeTemp, registerCleanup, RESIDENT_FIXTURE, trackContext, trackController } from './harness.js'

registerCleanup()
afterEach(() => vi.unstubAllEnvs())

const residentUrl = pathToFileURL(RESIDENT_FIXTURE).href
const payloadScript = (version: string) =>
  `require('node:fs').appendFileSync('resident-versions.log', JSON.stringify({ version: ${JSON.stringify(version)}, binary: __filename }) + '\\n')\nimport(${JSON.stringify(residentUrl)})\n`

const HOST_TARGET = currentTarget()
const HOST_DEP = `@dsh-uml-viewer/${HOST_TARGET}`
const HOST_BIN = SUPPORTED_TARGETS[HOST_TARGET]!

async function install(version: string, native = false): Promise<string> {
  const root = await makeTemp(`uml pkg ${version} `)
  const dep = HOST_DEP
  await writeFile(path.join(root, 'package.json'), JSON.stringify({ name: 'dsh-uml-viewer', version, optionalDependencies: { [dep]: version } }))
  const dir = path.join(root, 'node_modules', dep)
  await mkdir(path.join(dir, 'bin'), { recursive: true })
  await writeFile(path.join(dir, 'package.json'), JSON.stringify({ name: dep, version }))
  const exe = path.join(dir, 'bin', HOST_BIN)
  if (native) await copyFile(process.execPath, exe)
  else await writeFile(exe, payloadScript(version))
  return root
}

function spawnWrapped(spec: SpawnSpec, wrappers: Map<string, string>) {
  const [command, ...rest] = spec.argv
  const wrapper = wrappers.get(command!)
  const child = wrapper
    ? spawn(command!, [wrapper, ...rest], { cwd: spec.cwd, stdio: ['pipe', 'pipe', 'pipe'] })
    : spawn(process.execPath, [command!, ...rest], { cwd: spec.cwd, stdio: ['pipe', 'pipe', 'pipe'] })
  child.stderr.resume()
  const empty = { readFrom: () => ({ text: '', lossy: false }) }
  const done = new Promise<{ exitCode: number | null; signal: string | null }>((resolve, reject) => {
    child.on('error', reject)
    child.on('close', (exitCode, signal) => resolve({ exitCode, signal }))
  })
  return { stdin: child.stdin, stdout: child.stdout, stderr: child.stderr, collected: { stdout: empty, stderr: empty }, done, terminate: () => child.kill(), alive: () => child.exitCode === null }
}

async function host(dshHome: string, root: string, wrappers = new Map<string, string>()) {
  vi.stubEnv('UML_VIEWER_BIN', undefined)
  const projects: Record<string, string> = {}
  const agents: Record<string, Agent> = {}
  const services: HostServices = {
    tools: { register: () => () => {} },
    sandboxPolicy: { resolve: ({ session }) => ({ mode: 'danger-full-access', workspaceRoot: projects[session.id]! }) },
    workingDirectory: { get: session => projects[session.id]!, ensure: async agent => projects[agent.session.id]! },
    subprocess: { spawn: spec => spawnWrapped(spec, wrappers) },
    typert: { register: () => async () => {} },
    dshHomePath: (...segments: string[]) => path.join(dshHome, ...segments),
  }
  const ctx = trackContext(new Context())
  for (const [k, v] of Object.entries(services)) ctx.provide(k, v)
  const fiber = ctx.plugin(plugin, { root })
  await fiber
  const panel = async (session: string) => {
    const project = projects[session] ?? await makeTemp(`uml proj ${session} `)
    projects[session] = project
    agents[session] = { id: session, session: { id: session } }
    if (!existsSync(path.join(project, 'resident.json'))) await writeFile(path.join(project, 'resident.json'), JSON.stringify({ framePath: GOLDEN_FRAME }))
    const ctrl = trackController()
    const viewer = ctx.get('umlViewer') as unknown as ViewerService
    const iter = viewer.watch(agents[session]!, ctrl.signal)[Symbol.asyncIterator]()
    expect((await iter.next()).value as PanelEvent).toMatchObject({ kind: 'ready' })
    return {
      action: (value: PanelAction) => viewer.action(agents[session]!, value),
      runs: async () => (await readFile(path.join(project, 'resident-versions.log'), 'utf8')).trim().split('\n').map(l => JSON.parse(l)),
      close: async () => { await viewer.close(agents[session]!); ctrl.abort(); await iter.return?.(undefined) },
    }
  }
  return { panel, dispose: () => fiber.dispose() }
}

it('retains leased versions across upgrades, cleans up unleased versions, and validates store invariants', async () => {
  const dshHome = await makeTemp('uml versions ')
  const home = path.join(dshHome, 'dsh-uml-viewer')
  const old = await host(dshHome, await install('1.0.0'))
  const before = await old.panel('session-old')
  const updated = await host(dshHome, await install('1.1.0'))
  expect(existsSync(path.join(home, '1.0.0'))).toBe(true)
  expect(existsSync(path.join(home, '1.1.0', HOST_BIN))).toBe(true)

  await before.close()
  await old.dispose()
  expect(existsSync(path.join(home, '1.0.0'))).toBe(false)
  await updated.dispose()

  const src = path.join(await makeTemp('uml pin '), HOST_BIN)
  await writeFile(src, 'payload-a')
  expect(() => pinVersion(home, '../escape', src, HOST_BIN)).toThrow(/Invalid uml-viewer version/)
  const first = pinVersion(home, '2.0.0', src, HOST_BIN)
  const child = first.retain()
  first.release()
  expect(existsSync(path.join(home, '2.0.0', HOST_BIN))).toBe(true)
  const badSrc = path.join(await makeTemp('uml pin bad '), HOST_BIN)
  await writeFile(badSrc, 'payload-b')
  expect(() => pinVersion(home, '2.0.0', badSrc, HOST_BIN)).toThrow(/already pinned with different bytes/)
  child()
  const replaced = pinVersion(home, '2.0.0', badSrc, HOST_BIN)
  expect(createHash('sha256').update(await readFile(replaced.binary)).digest('hex'))
    .toBe(createHash('sha256').update('payload-b').digest('hex'))
  replaced.release()
})

it.skipIf(process.platform !== 'win32')('updates while a Windows exe in the old version directory is mapped and retries trash cleanup after exit', async () => {
  const dshHome = await makeTemp('uml win hold ')
  const home = path.join(dshHome, 'dsh-uml-viewer')
  const wrapper = path.join(await makeTemp('uml wrapper '), 'resident.cjs')
  await writeFile(wrapper, `require('node:fs').appendFileSync('resident-versions.log', JSON.stringify({ version: '1.0.0', binary: process.execPath }) + '\\n')\nimport(${JSON.stringify(residentUrl)})\n`)
  const nativeExe = path.join(home, '1.0.0', 'uml-viewer.exe')
  const old = await host(dshHome, await install('1.0.0', true), new Map([[nativeExe, wrapper]]))
  const before = await old.panel('session-old')
  expect(await before.runs()).toEqual([{ version: '1.0.0', binary: nativeExe }])

  const leases = path.join(home, 'leases', '1.0.0')
  const hour = new Date(Date.now() - 60 * 60_000)
  for (const lease of await readdir(leases)) {
    const file = path.join(leases, lease)
    await writeFile(file, JSON.stringify({ pid: 2 ** 22 + 17, version: '1.0.0' }))
    await utimes(file, hour, hour)
  }

  const updated = await host(dshHome, await install('1.1.0'))
  const fresh = await updated.panel('session-new')
  expect(await fresh.runs()).toEqual([{ version: '1.1.0', binary: path.join(home, '1.1.0', 'uml-viewer.exe') }])
  expect(existsSync(nativeExe)).toBe(true)
  await before.close()
  await old.dispose()
  await fresh.close()
  await updated.dispose()
  expect(existsSync(path.join(home, '1.0.0'))).toBe(false)

  const nativePkg = await install('3.0.0', true)
  const exe3 = path.join(home, '3.0.0', 'uml-viewer.exe')
  await mkdir(path.dirname(exe3), { recursive: true })
  await copyFile(path.join(nativePkg, 'node_modules', '@dsh-uml-viewer', 'win32-x64', 'bin', 'uml-viewer.exe'), exe3)
  const running = spawn(exe3, ['-e', 'setTimeout(() => {}, 60000)'], { stdio: 'ignore' })
  let heldDir: string | undefined
  try {
    await new Promise(r => setTimeout(r, 300))
    cleanupVersions(home)
    const holds = (await readdir(home)).filter(n => n.startsWith('.trash-') || n === '3.0.0')
    expect(holds).toHaveLength(1)
    heldDir = path.join(home, holds[0]!)
  } finally {
    const closed = new Promise(r => running.once('close', r))
    running.kill()
    await closed
  }
  const fd = openSync(path.join(heldDir!, 'uml-viewer.exe'), 'r+')
  closeSync(fd)
  cleanupVersions(home)
  expect((await readdir(home)).filter(n => n === '3.0.0' || n.startsWith('.trash-'))).toEqual([])
}, 60_000)
