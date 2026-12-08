import type { DisplayResult, IrResult, QualityToolResult } from '@dsh-uml-viewer/contracts'

export interface Session { readonly id: string }
export interface PromptSection {
  readonly name: string; readonly order: number; readonly text: string | ((context: unknown) => string); readonly interpolate?: boolean
}
export interface SystemPrompt { section(section: PromptSection): () => void; getSectionOrder?(name: string): number }
export interface Agent { readonly id: string; readonly session: Session; readonly ctx?: { readonly systemPrompt?: SystemPrompt } }
export interface ToolRunContext { agent?: Agent; signal: AbortSignal }
export interface SessionLogEvent { readonly type: string; readonly data?: { readonly source?: { readonly kind?: string; readonly rpcId?: string } } }
export interface SessionEventFeed { on(name: 'session/event', listener: (session: Session, event: SessionLogEvent) => void): () => boolean }

export interface Policy {
  mode: 'read-only' | 'workspace-write' | 'danger-full-access'
  workspaceRoot: string; additionalWritableRoots?: readonly string[]; sessionId?: string
}

export interface ConfinedArgv {
  argv: string[]; enforcement: 'full' | 'partial'; denialSignatures?: readonly string[]
  runnerFailureRules?: readonly { allowedExitCodes?: readonly number[]; fatalSignatures: readonly string[]; informationalLines?: readonly string[] }[]
}

export type StdinMode = 'ignore' | 'pipe'
export type OutputMode = 'pipe' | { readonly maxBytes: number; readonly spill?: { readonly maxBytes: number } }
export interface SpawnSpec {
  argv: readonly string[]; cwd: string
  stdio: { stdin: StdinMode; stdout: OutputMode; stderr: OutputMode; control?: 'pipe' }
  graceMs: number; signal?: AbortSignal
}
export interface WritableLike { write(chunk: string): boolean; end?(): void }
export interface ReadableLike {
  on(event: 'data', listener: (chunk: unknown) => void): unknown
  on(event: 'error' | 'end' | 'close', listener: (error?: unknown) => void): unknown
}
interface OutputReader { readFrom(offset: number): { text: string; lossy: boolean } }
export interface SubprocessHandle {
  stdin?: WritableLike | undefined; stdout?: ReadableLike | undefined; stderr?: ReadableLike | undefined
  collected: { stdout?: OutputReader; stderr?: OutputReader }
  done: Promise<{ exitCode: number | null; signal: string | null }>
  terminate(): void; waitForExit?(signal?: AbortSignal): Promise<boolean>
}
export interface TypertContribution {
  readonly package: string; readonly face: 'host'; readonly schemas: readonly unknown[]
  readonly model: { readonly services: readonly unknown[]; readonly events: readonly unknown[]; readonly objects: readonly unknown[] }
  readonly invocations: readonly unknown[]
}
export interface WebRoute { kind: 'exact' | 'prefix'; path: string; resource?(request: Request): Promise<Response> | Response }
export interface ToolDefinition {
  name: string; description: string; parameters: unknown; timeoutMs: number; isConcurrencySafe(args: unknown): boolean
  output: { schema: unknown; render(args: unknown, value: unknown): { type: 'text'; text: string }[] }
  execute(args: unknown, exec: ToolRunContext): Promise<IrResult | DisplayResult | QualityToolResult>
}
export interface SessionPromptRequest {
  readonly requestId: string; readonly sessionId: string; readonly mode: 'queue' | 'steer'
  readonly content: readonly { readonly type: 'text'; readonly text: string }[]; readonly clientTimeZone?: string
}
export interface HostServices {
  tools: { register(definition: ToolDefinition): () => void }
  workingDirectory: { get(session: Session): string; ensure(agent: Agent, signal: AbortSignal): Promise<string> }
  sandboxPolicy: { resolve(request: { session: Session }): Policy }
  subprocess: { spawn(spec: SpawnSpec): SubprocessHandle }
  sandbox?: { confine(argv: readonly string[], policy: Policy, signal: AbortSignal): Promise<ConfinedArgv> }
  typert?: { register(contribution: TypertContribution): () => Promise<void> | void }
  webServer?: { register(route: WebRoute): () => void }
  dshHomePath?: (...segments: string[]) => string
  sessionController?: { prompt(request: SessionPromptRequest, signal: AbortSignal): Promise<{ accepted: true }> }
}
