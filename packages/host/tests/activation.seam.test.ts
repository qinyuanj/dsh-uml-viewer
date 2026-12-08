import { Context } from '@deepseek-ai/cordis'
import { mkdir, readdir, readFile, stat, utimes, writeFile } from 'node:fs/promises'
import path from 'node:path'
import { afterEach, expect, it, vi } from 'vitest'
import {
  ACTIVATION_LOG, ACTIVATION_LOG_LIMIT, activationBinary, binaryArgv, packageRoot, recordActivation,
} from '../src/binary.js'
import type { Config } from '../src/binary.js'
import type { HostServices, SpawnSpec, ToolDefinition } from '../src/dsh.js'
import * as plugin from '../src/index.js'
import { makeTemp, registerCleanup, trackContext } from './harness.js'

registerCleanup()
afterEach(() => vi.unstubAllEnvs())

async function setup(installed = true) {
  vi.stubEnv('UML_VIEWER_BIN', undefined)
  const root = await makeTemp('uml activation ')
  const pkg = '@dsh-uml-viewer/win32-x64'
  await writeFile(path.join(root, 'package.json'), JSON.stringify({ name: 'dsh-uml-viewer', version: '1.0.0', optionalDependencies: { [pkg]: '1.0.0' } }))
  if (installed) {
    const dep = path.join(root, 'node_modules', pkg)
    await mkdir(path.join(dep, 'bin'), { recursive: true })
    await writeFile(path.join(dep, 'package.json'), JSON.stringify({ name: pkg, version: '1.0.0' }))
    await writeFile(path.join(dep, 'bin', 'uml-viewer.exe'), 'packaged executable bytes')
  }
  const definitions = new Map<string, ToolDefinition>()
  const spawns: SpawnSpec[] = []
  const home = path.join(root, 'scratch-dsh-home')
  const services: HostServices = {
    tools: { register(def) { definitions.set(def.name, def); return () => { definitions.delete(def.name) } } },
    workingDirectory: { get: () => root, ensure: async () => root },
    sandboxPolicy: { resolve: () => ({ mode: 'danger-full-access', workspaceRoot: root }) },
    subprocess: { spawn(spec) {
      spawns.push(spec)
      return {
        collected: { stdout: { readFrom: () => ({ text: '', lossy: false }) }, stderr: { readFrom: () => ({ text: '', lossy: false }) } },
        done: Promise.resolve({ exitCode: 0, signal: null }), terminate() {},
      }
    } },
    dshHomePath: (...segments) => path.join(home, ...segments),
  }
  const ctx = trackContext(new Context())
  for (const [key, value] of Object.entries(services)) ctx.provide(key, value)
  const load = (config: Config = {}) => Promise.resolve(ctx.plugin(plugin, { root, ...config }))
  const call = () => definitions.get('uml_ir')!.execute({ policy: 'policy.edn' }, {
    agent: { id: 'activation-session', session: { id: 'activation-session' } }, signal: new AbortController().signal,
  })
  return { root, home, definitions, spawns, load, call }
}

it('pins the win32-x64 packaged executable, reuses matching bytes, replaces unleased mismatches, and journals activations', async () => {
  const { home, definitions, load, call, spawns } = await setup()
  await load()
  const binary = path.join(home, 'dsh-uml-viewer', '1.0.0', 'uml-viewer.exe')
  expect(await readFile(binary, 'utf8')).toBe('packaged executable bytes')
  expect(definitions.size).toBe(5)
  expect(await call()).toMatchObject({ validResult: true })
  expect(spawns[0]!.argv[0]).toBe(binary)

  const earlier = new Date('2026-01-01T00:00:00Z')
  await utimes(binary, earlier, earlier)
  await load()
  expect((await stat(binary)).mtimeMs).toBe(earlier.getTime())

  const journal = (await readFile(path.join(home, 'dsh-uml-viewer', ACTIVATION_LOG), 'utf8')).trim().split('\n').map(l => JSON.parse(l))
  expect(journal).toHaveLength(2)
  expect(journal[0]).toMatchObject({ pid: process.pid, version: '1.0.0', source: 'pinned' })
})

it('prefers sibling profile package over nested registry copy and supports config/env/checkout overrides', async () => {
  vi.stubEnv('UML_VIEWER_BIN', undefined)
  const base = await makeTemp('uml sibling ')
  const profileModules = path.join(base, 'profile', 'node_modules')
  const pkgRoot = path.join(profileModules, 'dsh-uml-viewer')
  await mkdir(pkgRoot, { recursive: true })
  await writeFile(path.join(pkgRoot, 'package.json'), JSON.stringify({
    name: 'dsh-uml-viewer', version: '1.0.0', optionalDependencies: { '@dsh-uml-viewer/win32-x64': '1.0.0' },
  }))
  for (const [parent, payload] of [[profileModules, 'explicit'], [path.join(pkgRoot, 'node_modules'), 'nested']] as const) {
    const dir = path.join(parent, '@dsh-uml-viewer', 'win32-x64')
    await mkdir(path.join(dir, 'bin'), { recursive: true })
    await writeFile(path.join(dir, 'package.json'), JSON.stringify({ name: '@dsh-uml-viewer/win32-x64', version: '1.0.0' }))
    await writeFile(path.join(dir, 'bin', 'uml-viewer.exe'), payload)
  }
  const pinned = activationBinary({ root: pkgRoot }, path.join(base, 'home'))
  expect(await readFile(pinned.argv[0]!, 'utf8')).toBe('explicit')
  pinned.release()

  const { root, load, call, spawns } = await setup()
  const binary = [process.execPath, path.join(root, 'launcher.mjs')]
  await load({ binary })
  vi.stubEnv('UML_VIEWER_BIN', path.join(root, 'ignored.exe'))
  expect(await call()).toMatchObject({ validResult: true })
  expect(spawns[0]!.argv.slice(0, 2)).toEqual(binary)
})

it('refuses absent, mismatched, undeclared, or leased-corrupted packaged dependencies before exposing tools', async () => {
  const absent = await setup(false)
  await expect(absent.load()).rejects.toThrow(/Cannot load packaged binary @dsh-uml-viewer\/win32-x64@1.0.0/)
  expect(absent.definitions.size).toBe(0)

  const mismatch = await setup()
  await writeFile(path.join(mismatch.root, 'node_modules', '@dsh-uml-viewer', 'win32-x64', 'package.json'),
    JSON.stringify({ name: '@dsh-uml-viewer/win32-x64', version: '2.0.0' }))
  await expect(mismatch.load()).rejects.toThrow(/installed version is 2.0.0/)

  const undeclared = await setup()
  await writeFile(path.join(undeclared.root, 'package.json'), JSON.stringify({ name: 'dsh-uml-viewer', version: '1.0.0' }))
  await expect(undeclared.load()).rejects.toThrow(/missing the exact @dsh-uml-viewer\/win32-x64@1.0.0/)

  const leased = await setup()
  const pluginHome = path.join(leased.home, 'dsh-uml-viewer')
  const bin = path.join(pluginHome, '1.0.0', 'uml-viewer.exe')
  await mkdir(path.dirname(bin), { recursive: true })
  await writeFile(bin, 'other bytes')
  await mkdir(path.join(pluginHome, 'leases', '1.0.0'), { recursive: true })
  await writeFile(path.join(pluginHome, 'leases', '1.0.0', 'other.lease'), JSON.stringify({ pid: process.pid, version: '1.0.0' }))
  await expect(leased.load()).rejects.toThrow(/already pinned with different bytes/)
  expect(await readdir(path.join(pluginHome, 'leases', '1.0.0'))).toEqual(['other.lease'])
})

it('resolves checkout target/debug/uml-viewer.exe, stops packageRoot at node_modules, and caps activation log', async () => {
  const root = await makeTemp('uml checkout ')
  const exe = path.join(root, 'target', 'debug', 'uml-viewer.exe')
  await mkdir(path.dirname(exe), { recursive: true })
  await writeFile(exe, 'bin')
  expect(binaryArgv({}, root)).toEqual([exe])
  expect(() => binaryArgv({ binary: 'uml-viewer.exe' })).toThrow(/absolute executable/)

  const installed = path.join(root, 'node_modules', 'other', 'lib', 'host.js')
  await mkdir(path.dirname(installed), { recursive: true })
  await writeFile(path.join(root, 'package.json'), JSON.stringify({ name: 'dsh-uml-viewer' }))
  expect(() => packageRoot(installed)).toThrow(/Cannot locate/)

  const logHome = await makeTemp('uml log ')
  for (let i = 0; i < ACTIVATION_LOG_LIMIT + 5; i += 1) {
    recordActivation(logHome, { version: `1.0.${i}`, source: 'pinned', root, argv: [exe] })
  }
  const lines = (await readFile(path.join(logHome, ACTIVATION_LOG), 'utf8')).trim().split('\n')
  expect(lines).toHaveLength(ACTIVATION_LOG_LIMIT)
})
