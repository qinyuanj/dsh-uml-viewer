import { Context } from '@deepseek-ai/cordis'
import { spawn } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdir, mkdtemp, readFile, realpath, rm, writeFile } from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { afterEach, expect } from 'vitest'
import type { PanelAck, PanelEvent, PanelOwner, RequestStatusEntry } from '@dsh-uml-viewer/contracts'
import type { Agent, HostServices, Policy, SpawnSpec, ToolDefinition, ToolRunContext } from '../src/dsh.js'

export const BUILT_HOST_URL = new URL('../../../lib/host.js', import.meta.url).href
export const GOLDEN_FRAME = fileURLToPath(new URL('../../../crates/frame/tests/fixtures/frames/root.frame.json', import.meta.url))
export const UML_FIXTURE = [process.execPath, fileURLToPath(new URL('./fixtures/uml-viewer.mjs', import.meta.url))]
export const QUALITY_FIXTURE = [process.execPath, fileURLToPath(new URL('./fixtures/quality.mjs', import.meta.url))]
export const RESIDENT_FIXTURE = fileURLToPath(new URL('./fixtures/resident.mjs', import.meta.url))

export interface PromptSection { name: string; order: number; text: string | ((ctx: unknown) => string); interpolate?: boolean }
export interface FakeSystemPrompt { sections: PromptSection[]; section(s: PromptSection): () => void; getSectionOrder(n: string): number }
export interface PromptRequest { requestId: string; sessionId: string; mode: string; content: readonly { type: string; text: string }[] }
export type Route = { path: string; kind?: string; resource?: (req: Request) => Response | Promise<Response> }

const roots: string[] = []
const contexts: Context[] = []
const controllers: AbortController[] = []

export function registerCleanup(): void {
  afterEach(async () => {
    for (const c of controllers.splice(0)) c.abort()
    for (const ctx of contexts.splice(0)) await ctx.fiber.dispose()
    for (const root of roots.splice(0)) await rm(root, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 })
  })
}

export async function makeTemp(prefix: string): Promise<string> {
  const dir = await realpath(await mkdtemp(path.join(os.tmpdir(), prefix)))
  roots.push(dir)
  return dir
}

export function trackContext(ctx: Context): Context { contexts.push(ctx); return ctx }
export function trackController(c = new AbortController()): AbortController { controllers.push(c); return c }

export function localSubprocess(spec: SpawnSpec) {
  const child = spawn(spec.argv[0]!, spec.argv.slice(1), { cwd: spec.cwd, stdio: ['pipe', 'pipe', 'pipe'], signal: spec.signal })
  const chunks = { stdout: [] as Buffer[], stderr: [] as Buffer[] }
  child.stdout.on('data', (b: Buffer) => chunks.stdout.push(b))
  child.stderr.on('data', (b: Buffer) => chunks.stderr.push(b))
  const reader = (key: 'stdout' | 'stderr') => ({ readFrom: () => {
    const data = Buffer.concat(chunks[key])
    const m = spec.stdio[key]
    const max = typeof m === 'object' ? m.maxBytes : data.length
    return { text: data.subarray(0, max).toString(), lossy: data.length > max }
  } })
  return {
    stdin: child.stdin, stdout: child.stdout, stderr: child.stderr,
    collected: { stdout: reader('stdout'), stderr: reader('stderr') },
    done: new Promise<{ exitCode: number | null; signal: string | null }>((resolve, reject) => {
      child.on('error', reject)
      child.on('close', (exitCode, signal) => resolve({ exitCode, signal }))
    }),
    terminate: () => child.kill(),
    alive: () => child.exitCode === null && child.signalCode === null,
    waitForExit: async () => true,
  }
}

export function fakeSystemPrompt(): FakeSystemPrompt {
  const sections: PromptSection[] = []
  return {
    sections,
    section(section) {
      sections.push(section)
      return () => { const i = sections.indexOf(section); if (i >= 0) sections.splice(i, 1) }
    },
    getSectionOrder: () => 100,
  }
}

export async function until(condition: () => boolean, ms = 5000): Promise<void> {
  const deadline = Date.now() + ms
  while (!condition()) {
    if (Date.now() > deadline) throw new Error('timed out waiting for expected state')
    await new Promise(resolve => setTimeout(resolve, 10))
  }
}

export async function setupHost(options: {
  binary?: string[]
  mode?: Policy['mode']
  sessions?: string[]
  resident?: Record<string, unknown> | ((id: string) => Record<string, unknown>)
  quality?: Record<string, unknown>
  controller?: boolean
  late?: boolean
  plugin?: typeof import('../src/index.js')
} = {}) {
  const plugin = options.plugin ?? await import(BUILT_HOST_URL) as typeof import('../src/index.js')
  const home = await makeTemp('uml host home ')
  const sessionIds = options.sessions ?? ['session-a', 'session-b']
  const projects: Record<string, string> = {}
  const prompts: Record<string, FakeSystemPrompt> = {}
  const agents: Record<string, Agent> = {}
  for (const id of sessionIds) {
    const root = await makeTemp(`uml host ${id} `)
    projects[id] = root
    await mkdir(path.join(root, 'examples'))
    await writeFile(path.join(root, 'examples', 'sample.policy.edn'), '{:out "diagram.edn"}')
    await writeFile(path.join(root, 'fake-binary.json'), JSON.stringify({ exitCode: 0 }))
    if (options.quality !== undefined) await writeFile(path.join(root, 'quality-binary.json'), JSON.stringify(options.quality))
    const resCfg = typeof options.resident === 'function' ? options.resident(id) : options.resident
    await writeFile(path.join(root, 'resident.json'), JSON.stringify({ framePath: GOLDEN_FRAME, ...resCfg }))
    prompts[id] = fakeSystemPrompt()
    agents[id] = { id, session: { id }, ctx: { systemPrompt: prompts[id] } } as unknown as Agent
  }
  let mode: Policy['mode'] = options.mode ?? 'danger-full-access'
  let spawns = 0
  const definitions = new Map<string, ToolDefinition>()
  const contributions: unknown[] = []
  const routes: Route[] = []
  const admitted: PromptRequest[] = []
  const started: PromptRequest[] = []
  let holdFn: ((req: PromptRequest) => Promise<void>) | null = null
  let rejectFn: ((req: PromptRequest) => Error | null) | null = null
  const sessionController = {
    async prompt(request: PromptRequest, signal: AbortSignal) {
      expect(signal).toBeInstanceOf(AbortSignal)
      started.push(request)
      if (holdFn) await holdFn(request)
      const err = rejectFn?.(request)
      if (err) throw err
      admitted.push(request)
      return { accepted: true as const }
    },
  }
  const services: HostServices & Record<string, unknown> = {
    tools: { register(def) { definitions.set(def.name, def); return () => { definitions.delete(def.name) } } },
    sandboxPolicy: { resolve: ({ session }) => ({ mode, workspaceRoot: projects[session.id]! }) },
    workingDirectory: { get: session => projects[session.id]!, ensure: async agent => projects[agent.session.id]! },
    subprocess: { spawn(spec) { spawns += 1; return localSubprocess(spec) } },
    sandbox: { confine: async argv => ({ argv: [...argv], enforcement: 'full' }) },
    typert: { register(c: unknown) { contributions.push(c); return async () => { contributions.splice(contributions.indexOf(c), 1) } } },
    webServer: { register(r: Route) { routes.push(r); return () => { routes.splice(routes.indexOf(r), 1) } } },
    dshHomePath: (...segments: string[]) => path.join(home, ...segments),
    ...(options.controller === false ? {} : { sessionController }),
  }
  const ctx = trackContext(new Context())
  for (const [key, value] of Object.entries(services)) {
    if (value === undefined) continue
    if (options.late && (key === 'typert' || key === 'webServer')) continue
    ctx.provide(key, value)
  }
  const fiber = ctx.plugin(plugin, { binary: options.binary ?? UML_FIXTURE, home: path.join(home, 'dsh-uml-viewer') })
  await fiber
  const viewer = () => ctx.get('umlViewer') as unknown as {
    watch(agent: Agent, signal: AbortSignal): AsyncIterable<PanelEvent>
    watchOwned(agent: Agent, owner: PanelOwner, language: string | null, signal: AbortSignal): AsyncIterable<PanelEvent>
    action(agent: Agent, action: unknown): Promise<PanelAck>
    close(agent: Agent): Promise<{ closed: boolean }>
    closeOwned(agent: Agent, owner: PanelOwner): Promise<{ closed: boolean }>
  }
  const tool = async (name: string, args: unknown, session = sessionIds[0]!, signal?: AbortSignal) => {
    const def = definitions.get(name)
    expect(def, `Cordis mounted ${name}`).toBeDefined()
    return def!.execute(args, { agent: agents[session], signal: signal ?? new AbortController().signal } as ToolRunContext) as unknown as Promise<Record<string, unknown>>
  }
  const open = async (session = sessionIds[0]!, owned?: { holderId: string; pageId?: string; language?: string | null }) => {
    const controller = trackController()
    const iter = (owned
      ? viewer().watchOwned(agents[session]!, { pageId: owned.pageId ?? 'page-1', holderId: owned.holderId }, owned.language ?? null, controller.signal)
      : viewer().watch(agents[session]!, controller.signal))[Symbol.asyncIterator]()
    const ready = (await iter.next()).value as PanelEvent
    expect(ready).toMatchObject({ kind: 'ready' })
    const events: PanelEvent[] = []
    void (async () => {
      for (;;) {
        const next = await iter.next().catch(() => ({ done: true as const, value: undefined }))
        if (next.done) return
        events.push(next.value)
      }
    })()
    const statuses = () => events.flatMap(e => e.kind === 'request-status' ? [e.requests] : [])
    return {
      ready, events, statuses,
      async status(cond: (list: RequestStatusEntry[]) => boolean) {
        await until(() => { const last = statuses().at(-1); return last !== undefined && cond(last) })
        return statuses().at(-1)!
      },
      close: async () => { controller.abort(); await iter.return?.(undefined) },
    }
  }
  const act = (session: string, action: Record<string, unknown>) => viewer().action(agents[session]!, action)
  const actionsLog = async (session = sessionIds[0]!): Promise<Record<string, unknown>[]> => {
    const file = path.join(projects[session]!, 'resident-actions.log')
    if (!existsSync(file)) return []
    return (await readFile(file, 'utf8')).trimEnd().split('\n').filter(Boolean).map(l => JSON.parse(l))
  }
  const appendEvent = (session: string, event: Record<string, unknown>) =>
    (ctx as unknown as { emit(n: string, ...a: unknown[]): void }).emit('session/event', { id: session }, event)
  return {
    home, projects, prompts, agents, definitions, services, contributions, routes, ctx, fiber,
    admitted, started, viewer, tool, open, act, actionsLog, appendEvent,
    setMode: (m: Policy['mode']) => { mode = m },
    spawnCount: () => spawns,
    hold: (fn: typeof holdFn) => { holdFn = fn },
    reject: (fn: typeof rejectFn) => { rejectFn = fn },
    texts: () => admitted.map(r => r.content[0]!.text),
  }
}
