import { createHash, randomUUID } from 'node:crypto'
import {
  chmodSync, closeSync, copyFileSync, mkdirSync, openSync, readdirSync, readFileSync, renameSync, rmdirSync, rmSync,
  statSync, unlinkSync, utimesSync, writeFileSync,
} from 'node:fs'
import path from 'node:path'

export const VERSION_PATTERN = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/
export const LEASE_TTL_MS = 10 * 60_000
const HEARTBEAT_MS = 60_000
const BUSY = ['EPERM', 'EACCES', 'EBUSY']

export interface PinnedVersion {
  readonly binary: string
  retain(): () => void
  release(): void
}

interface Digest { size: number; sha256: string }

const errorCode = (error: unknown) => (error as NodeJS.ErrnoException | undefined)?.code
const once = (fn: () => void): (() => void) => { let done = false; return () => { if (!done) { done = true; fn() } } }
const pause = (ms: number): void => { Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms) }

function digest(file: string): Digest {
  const bytes = readFileSync(file)
  return { size: bytes.length, sha256: createHash('sha256').update(bytes).digest('hex') }
}

function sameDigest(file: string, expected: Digest): boolean {
  try { return statSync(file).size === expected.size && digest(file).sha256 === expected.sha256 } catch { return false }
}

function writeAtomic(file: string, text: string): void {
  const temp = `${file}.${process.pid}.${randomUUID()}.tmp`
  writeFileSync(temp, text)
  try {
    for (let attempt = 0; ; attempt += 1) {
      try { renameSync(temp, file); return } catch (error) {
        if (attempt >= 50 || !BUSY.includes(errorCode(error) ?? '')) throw error
        pause(10 + Math.floor(Math.random() * 20))
      }
    }
  } finally { rmSync(temp, { force: true }) }
}

function isHeld(directory: string): boolean {
  // On POSIX (including macOS), opening a running executable with 'r+' succeeds
  // and does not indicate an active process; lease files track liveness instead.
  if (process.platform !== 'win32') return false
  let names: string[]
  try { names = readdirSync(directory) } catch { return false }
  for (const name of names) {
    let fd: number | undefined
    try { fd = openSync(path.join(directory, name), 'r+') } catch (error) {
      if (BUSY.includes(errorCode(error) ?? '')) return true
    } finally { if (fd !== undefined) closeSync(fd) }
  }
  return false
}

function removeQuietly(target: string): boolean {
  try { rmSync(target, { recursive: true, force: true }); return true } catch { return false }
}

function readPid(file: string): number | null {
  const record = JSON.parse(readFileSync(file, 'utf8')) as { pid?: unknown }
  return Number.isSafeInteger(record.pid) ? record.pid as number : null
}

function processAlive(pid: number): boolean {
  if (pid <= 0) return false
  try { process.kill(pid, 0); return true } catch (error) { return errorCode(error) !== 'ESRCH' }
}

function ownerMayBeAlive(file: string): boolean {
  const pid = readPid(file)
  return pid !== null && processAlive(pid)
}

function lockAge(lock: string): number | null {
  try { return Date.now() - statSync(lock).mtimeMs } catch { return null }
}

function withStoreLock<T>(home: string, run: () => T): T {
  const lock = path.join(home, '.store-lock')
  const owner = path.join(lock, 'owner.json')
  const deadline = Date.now() + 2_000
  for (;;) {
    let acquired = false
    try { mkdirSync(lock); acquired = true } catch (error) {
      if (errorCode(error) !== 'EEXIST') throw error
    }
    if (acquired) {
      try { writeFileSync(owner, JSON.stringify({ pid: process.pid })); return run() } finally { removeQuietly(lock) }
    }
    const age = lockAge(lock)
    if (age !== null && age > LEASE_TTL_MS) { removeQuietly(lock); continue }
    let holder: number | null = null
    try {
      holder = readPid(owner)
      if (holder !== null && !processAlive(holder)) { removeQuietly(lock); continue }
    } catch (error) {
      if (age !== null && age > 2_000) { removeQuietly(lock); continue }
      if (errorCode(error) !== 'ENOENT' && age === null) throw error
    }
    if (Date.now() >= deadline) {
      throw new Error(`uml-viewer version store ${lock} is held${holder === null ? '' : ` by pid ${holder}`}; it is reclaimed automatically once that process exits`)
    }
    pause(5 + Math.floor(Math.random() * 15))
  }
}

function scanLeases(home: string, version: string, own?: string, now = Date.now(), prune = true): { count: number; pids: number[] } {
  const directory = path.join(home, 'leases', version)
  const pids: number[] = []
  let names: string[]
  try { names = readdirSync(directory) } catch { return { count: 0, pids } }
  let count = 0
  for (const name of names) {
    const file = path.join(directory, name)
    if (file === own) continue
    try {
      if (now - statSync(file).mtimeMs < LEASE_TTL_MS || ownerMayBeAlive(file)) {
        count += 1
        const pid = readPid(file)
        if (pid !== null) pids.push(pid)
      } else if (prune) { unlinkSync(file) }
    } catch (error) {
      if (prune && errorCode(error) !== 'ENOENT') count += 1
    }
  }
  if (prune && count === 0 && own === undefined) { try { rmdirSync(directory) } catch {} }
  return { count, pids }
}

function acquireLease(home: string, version: string): { file: string; stop(): void } {
  const directory = path.join(home, 'leases', version)
  mkdirSync(directory, { recursive: true })
  const file = path.join(directory, `${process.pid}-${randomUUID()}.lease`)
  const write = (now: Date) => writeFileSync(file, `${JSON.stringify({ pid: process.pid, version, since: now.toISOString() })}\n`)
  write(new Date())
  const timer = setInterval(() => {
    const now = new Date()
    try { utimesSync(file, now, now) } catch {
      try { mkdirSync(directory, { recursive: true }); write(now) } catch {}
    }
  }, HEARTBEAT_MS)
  timer.unref()
  return { file, stop() { clearInterval(timer); try { unlinkSync(file) } catch {} } }
}

function stage(home: string, source: string, name: string, expected: Digest): string {
  const staging = path.join(home, `.staging-${randomUUID()}`)
  mkdirSync(staging)
  try {
    const binary = path.join(staging, name)
    copyFileSync(source, binary)
    if (process.platform !== 'win32') chmodSync(binary, 0o755)
    if (!sameDigest(binary, expected)) throw new Error('the copied executable does not match the installed payload')
    return staging
  } catch (error) { removeQuietly(staging); throw error }
}

export function pinVersion(home: string, version: string, source: string, name: string): PinnedVersion {
  if (!VERSION_PATTERN.test(version)) throw new Error(`Invalid uml-viewer version directory name: ${version}`)
  mkdirSync(home, { recursive: true })
  return withStoreLock(home, () => pinLocked(home, version, source, name))
}

function pinLocked(home: string, version: string, source: string, name: string): PinnedVersion {
  const lease = acquireLease(home, version)
  try {
    const expected = digest(source)
    const directory = path.join(home, version)
    const binary = path.join(directory, name)
    if (!sameDigest(binary, expected)) publish(home, version, directory, binary, source, name, expected, lease.file)
    writeAtomic(path.join(home, 'current.json'), `${JSON.stringify({ version, ...expected })}\n`)
    cleanupUnlocked(home, version)
    let holders = 1
    const drop = (): void => {
      holders -= 1
      if (holders === 0) { lease.stop(); cleanupVersions(home) }
    }
    return {
      binary,
      retain() {
        if (holders === 0) throw new Error('This uml-viewer activation has ended, most likely because the plugin was updated; open the panel again to use the current version')
        holders += 1
        return once(drop)
      },
      release: once(drop),
    }
  } catch (error) { lease.stop(); throw error }
}

function publish(home: string, version: string, directory: string, binary: string, source: string, name: string,
  expected: Digest, ownLease: string): void {
  const staging = stage(home, source, name, expected)
  try {
    for (let attempt = 0; attempt < 3; attempt += 1) {
      try { renameSync(staging, directory); return } catch (error) {
        if (!['EEXIST', 'ENOTEMPTY', ...BUSY].includes(errorCode(error) ?? '')) throw error
      }
      if (sameDigest(binary, expected)) return
      try { statSync(directory) } catch { continue }
      const leases = scanLeases(home, version, ownLease)
      if (leases.count > 0 || isHeld(directory)) {
        const who = leases.pids.length
          ? `another activation in pid ${leases.pids.join(', ')} (a panel opened before this reload, or another DSH host)`
          : 'a running process'
        throw new Error(`uml-viewer ${version} is already pinned with different bytes and is in use by ${who}; close its viewer panels or restart DSH, then reload the plugin`)
      }
      const trash = path.join(home, `.trash-${randomUUID()}`)
      try { renameSync(directory, trash) } catch (error) {
        throw new Error(`uml-viewer ${version} is already pinned with different bytes and cannot be replaced while in use (${errorCode(error) ?? String(error)}); close its viewer panels or restart DSH, then reload the plugin`)
      }
      removeQuietly(trash)
    }
    throw new Error(`Cannot publish uml-viewer ${version} under ${home}: the version directory kept changing`)
  } finally { removeQuietly(staging) }
}

function currentVersion(home: string): string | null {
  try {
    const record = JSON.parse(readFileSync(path.join(home, 'current.json'), 'utf8')) as { version?: unknown }
    return typeof record.version === 'string' ? record.version : null
  } catch { return null }
}

export function cleanupVersions(home: string, keep?: string): void {
  try { withStoreLock(home, () => cleanupUnlocked(home, keep)) } catch {}
}

function cleanupUnlocked(home: string, keep?: string): void {
  let names: string[]
  try { names = readdirSync(home) } catch { return }
  const current = currentVersion(home)
  const now = Date.now()
  for (const name of names) {
    const entry = path.join(home, name)
    if (name.startsWith('.trash-')) { if (!isHeld(entry)) removeQuietly(entry); continue }
    if (name.startsWith('.staging-') || (name.startsWith('current.json.') && name.endsWith('.tmp'))) {
      try { if (now - statSync(entry).mtimeMs > LEASE_TTL_MS) removeQuietly(entry) } catch {}
      continue
    }
    if (!VERSION_PATTERN.test(name) || name === current || name === keep) continue
    try { if (!statSync(entry).isDirectory()) continue } catch { continue }
    if (scanLeases(home, name, undefined, now).count > 0 || isHeld(entry)) continue
    retire(home, name, entry)
  }
}

function retire(home: string, version: string, entry: string): void {
  const trash = path.join(home, `.trash-${randomUUID()}`)
  try { renameSync(entry, trash) } catch { return }
  if (scanLeases(home, version).count > 0 || isHeld(trash)) {
    try { renameSync(trash, entry); return } catch {}
  }
  removeQuietly(trash)
}
