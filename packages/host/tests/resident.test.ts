import { EventEmitter } from 'node:events'
import { readFileSync } from 'node:fs'
import { afterEach, expect, it, vi } from 'vitest'
import { RESIDENT_LINE_MAX_BYTES } from '@dsh-uml-viewer/contracts'
import type { Agent, HostServices, SubprocessHandle } from '../src/dsh.js'
import { PANEL_QUEUE_MAX_BYTES, PANEL_QUEUE_MAX_ITEMS, ResidentConnection, ResidentSessions } from '../src/resident.js'
import type { QueueSize } from '../src/resident.js'
import type { SessionStates } from '../src/state.js'
import { GOLDEN_FRAME } from './harness.js'

afterEach(() => vi.useRealTimers())

const goldenJson = JSON.parse(readFileSync(GOLDEN_FRAME, 'utf8'))
const frameLine = (seq: number) => `${JSON.stringify({ version: 1, seq, event: 'frame', frame: goldenJson })}\n`
const errorLine = (message: string) => `${JSON.stringify({ version: 1, seq: null, event: 'error', message })}\n`
const bytes = (text: string) => Buffer.byteLength(text, 'utf8')

function spawnFixture() {
  const stdout = new EventEmitter()
  let spawned!: (child: SubprocessHandle) => void
  const didSpawn = new Promise<SubprocessHandle>(r => { spawned = r })
  let exited!: (o: { exitCode: number | null; signal: string | null }) => void
  let terminations = 0
  const child: SubprocessHandle = {
    stdin: { write: () => true }, stdout: stdout as unknown as SubprocessHandle['stdout'], collected: {},
    done: new Promise(r => { exited = r }),
    terminate() { terminations += 1; exited({ exitCode: null, signal: 'SIGBREAK' }) },
  }
  const services = {
    sandboxPolicy: { resolve: () => ({ mode: 'workspace-write', workspaceRoot: process.cwd() }) },
    workingDirectory: { ensure: async () => process.cwd(), get: () => process.cwd() },
    subprocess: { spawn: () => { spawned(child); return child } },
    sandbox: { confine: async (argv: string[]) => ({ argv, enforcement: 'full' }) },
  } as unknown as HostServices
  const sessions = new ResidentSessions(services, { binary: [process.execPath] }, { read: async () => null, write: async () => undefined } as unknown as SessionStates)
  return { sessions, agent: { id: 's', session: { id: 's' } } as Agent, stdout, didSpawn, terminations: () => terminations }
}

function conn(maxLineBytes?: number, queueMax?: QueueSize) {
  let terminations = 0
  const child = { stdin: { write: () => true }, stdout: new EventEmitter(), collected: {}, done: new Promise(() => undefined), terminate() { terminations += 1 } } as unknown as SubprocessHandle
  return { resident: new ResidentConnection('s', process.cwd(), child, false, maxLineBytes, queueMax), terminations: () => terminations }
}

it('terminates residents that emit malformed first lines, non-ready events, or time out', async () => {
  for (const [payload, err] of [['not-json\n', /refused to start/], ['{"version":1,"seq":1,"event":"ack"}\n', /instead of ready/]] as const) {
    const h = spawnFixture()
    const opening = h.sessions.open(h.agent, new AbortController().signal)
    await h.didSpawn
    h.stdout.emit('data', payload)
    await expect(opening).rejects.toThrow(err)
    expect(h.terminations()).toBe(1)
  }
  vi.useFakeTimers()
  const t = spawnFixture()
  const opening = t.sessions.open(t.agent, new AbortController().signal)
  await t.didSpawn
  const rejected = expect(opening).rejects.toThrow(/did not report ready/)
  await vi.advanceTimersByTimeAsync(20_000)
  await rejected
  expect(t.terminations()).toBe(1)
})

it('handles split UTF-8, additive events, and line byte limits', async () => {
  expect(conn().resident.maxLineBytes).toBe(RESIDENT_LINE_MAX_BYTES)
  expect(conn().resident.queueMax).toEqual({ items: PANEL_QUEUE_MAX_ITEMS, bytes: PANEL_QUEUE_MAX_BYTES })

  const h = conn()
  const q = h.resident.attach()
  h.resident.ingest(`${JSON.stringify({ version: 1, seq: null, event: 'future', x: 1 })}\n`)
  const raw = Buffer.from(errorLine('源码窗口'), 'utf8')
  h.resident.ingest(raw.subarray(0, 40))
  h.resident.ingest(raw.subarray(40))
  expect((await q.next()).value).toMatchObject({ event: 'error', message: '源码窗口' })

  const line = errorLine('中文').slice(0, -1)
  const over = conn(bytes(line) - 1)
  const oq = over.resident.attach()
  const pending = over.resident.request({ action: 'card' })
  over.resident.ingest(`${line}\n`)
  await expect(pending).rejects.toThrow(/JSONL record over/)
  expect((await oq.next()).value).toMatchObject({ event: 'error', message: expect.stringMatching(/resident was stopped/) })
  expect(over.terminations()).toBe(1)
})

it('drops stale unread frames on queue overflow without dropping error events', async () => {
  const h = conn(undefined, { items: 3, bytes: 1 << 24 })
  const q = h.resident.attach()
  for (let seq = 1; seq <= 5; seq += 1) h.resident.ingest(frameLine(seq))
  const seen = [await q.next(), await q.next(), await q.next()].map(r => (r.value as { seq: number }).seq)
  expect(seen).toEqual([3, 4, 5])
  expect(h.terminations()).toBe(0)

  const errOnly = conn(undefined, { items: 2, bytes: 1 << 24 })
  const eq = errOnly.resident.attach()
  for (const m of ['one', 'two', 'three']) errOnly.resident.ingest(errorLine(m))
  expect((await eq.next()).value).toMatchObject({ message: 'one' })
  expect((await eq.next()).value).toMatchObject({ message: 'two' })
  expect((await eq.next()).value).toMatchObject({ message: 'three' })
  expect((await eq.next()).value).toMatchObject({ event: 'error', message: expect.stringMatching(/fell behind/) })
})

it('updates latestFrame camera and viewport when resident answers with ack', async () => {
  const { resident } = conn()
  resident.ingest(frameLine(1))
  expect(resident.latestFrame).not.toBeNull()

  const cam = resident.request({ action: 'camera', x: -105.5, y: -357.5, zoom: 1.25 })
  resident.ingest(`${JSON.stringify({ version: 1, seq: 1, event: 'ack' })}\n`)
  await cam
  expect(resident.latestFrame?.camera).toEqual({ x: -105.5, y: -357.5, zoom: 1.25 })

  const vp = resident.request({ action: 'viewport', width: 900, height: 640 })
  resident.ingest(`${JSON.stringify({ version: 1, seq: 2, event: 'ack' })}\n`)
  await vp
  expect(resident.latestFrame?.viewport).toEqual({ width: 900, height: 640 })
})
