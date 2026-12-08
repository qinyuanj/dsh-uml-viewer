import { appendFileSync, existsSync, mkdirSync, readFileSync, statSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { pinVersion, VERSION_PATTERN } from './versions.js'

export const ACTIVATION_LOG = 'activations.jsonl'
export const ACTIVATION_LOG_LIMIT = 64
export const SUPPORTED_TARGETS: Readonly<Record<string, string>> = {
  'win32-x64': 'uml-viewer.exe',
  'darwin-arm64': 'uml-viewer',
}

export function currentTarget(): string {
  return `${process.platform}-${process.arch}`
}

function binaryNameFor(target: string): string {
  return SUPPORTED_TARGETS[target] ?? (process.platform === 'win32' ? 'uml-viewer.exe' : 'uml-viewer')
}

export interface ActivationRecord {
  readonly version: string | null
  readonly source: 'pinned' | 'unpinned'
  readonly root: string
  readonly argv: readonly string[]
}

export function recordActivation(home: string | undefined, record: ActivationRecord, now = new Date()): void {
  if (!home) return
  try {
    mkdirSync(home, { recursive: true })
    const file = path.join(home, ACTIVATION_LOG)
    appendFileSync(file, `${JSON.stringify({ at: now.toISOString(), pid: process.pid, ...record })}\n`)
    const kept = readFileSync(file, 'utf8').split('\n').filter(line => line.trim() !== '')
    if (kept.length > ACTIVATION_LOG_LIMIT) writeFileSync(file, `${kept.slice(-ACTIVATION_LOG_LIMIT).join('\n')}\n`)
  } catch {}
}

export interface Config {
  binary?: string | readonly string[]
  home?: string
  root?: string
}

export interface ActivatedBinary {
  readonly argv: string[]
  readonly version: string | null
  readonly source: 'pinned' | 'unpinned'
  readonly root: string
  retain(): () => void
  release(): void
}

const unpinned = (argv: string[], root: string): ActivatedBinary => ({
  argv, version: null, source: 'unpinned', root, retain: () => () => {}, release: () => {},
})

export function packageRoot(moduleFile: string = fileURLToPath(import.meta.url)): string {
  let dir = path.dirname(moduleFile)
  for (;;) {
    const manifest = path.join(dir, 'package.json')
    if (existsSync(manifest) && JSON.parse(readFileSync(manifest, 'utf8')).name === 'dsh-uml-viewer') return dir
    const parent = path.dirname(dir)
    if (parent === dir || path.basename(parent) === 'node_modules') {
      throw new Error(`Cannot locate the dsh-uml-viewer package root of ${moduleFile}`)
    }
    dir = parent
  }
}

export function activationBinary(config: Config, home: string | undefined): ActivatedBinary {
  const target = currentTarget()
  const binaryName = SUPPORTED_TARGETS[target]
  if (!binaryName) {
    throw new Error(`Unsupported host ${process.platform}/${process.arch}; supported hosts are ${Object.keys(SUPPORTED_TARGETS).join(', ')}.`)
  }
  const root = config.root ?? packageRoot()
  if (config.binary !== undefined || process.env.UML_VIEWER_BIN !== undefined) return unpinned(binaryArgv(config, root), root)
  const manifest = JSON.parse(readFileSync(path.join(root, 'package.json'), 'utf8'))
  if (manifest.private === true && !manifest.optionalDependencies) return unpinned(binaryArgv(config, root), root)
  const dependency = `@dsh-uml-viewer/${target}`
  if (manifest.optionalDependencies?.[dependency] !== manifest.version) {
    throw new Error(`Packaged dsh-uml-viewer is missing the exact ${dependency}@${manifest.version} optional dependency declaration`)
  }
  if (typeof manifest.version !== 'string' || !VERSION_PATTERN.test(manifest.version)) {
    throw new Error('Packaged dsh-uml-viewer has an invalid version')
  }
  let source: string
  try {
    const modules = path.dirname(root)
    const direct = path.basename(modules) === 'node_modules' ? path.join(modules, dependency, 'package.json') : null
    const dependencyManifest = direct && existsSync(direct)
      ? direct : createRequire(path.join(root, 'package.json')).resolve(`${dependency}/package.json`)
    const installed = JSON.parse(readFileSync(dependencyManifest, 'utf8'))
    if (installed.version !== manifest.version) throw new Error(`installed version is ${installed.version}`)
    source = path.join(path.dirname(dependencyManifest), 'bin', binaryName)
    if (!statSync(source).isFile()) throw new Error('executable payload is not a file')
  } catch (error) {
    throw new Error(`Cannot load packaged binary ${dependency}@${manifest.version}: ${error instanceof Error ? error.message : String(error)}. Reinstall dsh-uml-viewer with optional dependencies enabled.`)
  }
  if (!home) throw new Error('Cannot pin packaged uml-viewer binary: configure home or provide dshHomePath / DSH_HOME')
  const pinned = pinVersion(home, manifest.version, source, binaryName)
  return { argv: [pinned.binary], version: manifest.version, source: 'pinned', root, retain: pinned.retain, release: pinned.release }
}

export function binaryArgv(config: Config, root?: string): string[] {
  const configured = config.binary ?? process.env.UML_VIEWER_BIN
  if (configured !== undefined) {
    const argv = typeof configured === 'string' ? [configured] : [...configured]
    if (!argv.length || argv.some(v => typeof v !== 'string' || v.includes('\0')) || !path.isAbsolute(argv[0]!)) {
      throw new Error('binary / UML_VIEWER_BIN must name an absolute executable (not a shell command)')
    }
    return argv
  }
  const directory = root ?? packageRoot()
  const binaryName = binaryNameFor(currentTarget())
  for (const profile of ['debug', 'release']) {
    const binary = path.join(directory, 'target', profile, binaryName)
    if (existsSync(binary)) return [binary]
  }
  throw new Error(`No uml-viewer binary: set UML_VIEWER_BIN to an absolute executable or build target/debug/${binaryName} (target/release is also checked)`)
}
