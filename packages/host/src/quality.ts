import { realpathSync } from 'node:fs'
import path from 'node:path'
import { parseQualityResult } from '@dsh-uml-viewer/contracts'
import type { QualityOperation, QualityToolResult } from '@dsh-uml-viewer/contracts'
import { binaryArgv } from './binary.js'
import type { Config } from './binary.js'
import type { HostServices, ToolRunContext } from './dsh.js'
import { confinementError, prepareConfinedCommand, spawnCommand } from './process.js'

const ATTEMPTED_TOOL: Record<QualityOperation, string> = { crap: 'crapper', mutate: 'mutator', dry: 'dryer' }
const STDERR_TAIL_LINES = 10
const STDERR_TAIL_CHARS = 2000

export function qualityResult(operation: QualityOperation, projectRoot: string, patch: Partial<QualityToolResult> = {}): QualityToolResult {
  return {
    version: 1, operation, projectRoot, exitCode: null, validResult: false,
    crapScope: null, configured: false, tool: ATTEMPTED_TOOL[operation], reason: null, ...patch,
  }
}

function stderrTail(stderr: string): string | null {
  const lines = stderr.split(/\r?\n/).map(l => l.trimEnd()).filter(l => l.trim() !== '')
  if (lines.length === 0) return null
  let shown = lines.slice(-STDERR_TAIL_LINES)
  let text = shown.join('\n')
  if (text.length > STDERR_TAIL_CHARS) {
    const cut = text.slice(text.length - STDERR_TAIL_CHARS)
    const boundary = cut.indexOf('\n')
    text = boundary === -1 ? cut : cut.slice(boundary + 1)
    shown = text.split('\n')
  }
  const omitted = lines.length - shown.length
  return omitted > 0 ? `last ${shown.length} of ${lines.length} stderr lines:\n${text}` : text
}

const normRoot = (value: string) => {
  let resolved: string
  try { resolved = realpathSync(value) } catch { resolved = path.resolve(value) }
  return resolved.replace(/[\\/]+$/, '').toLowerCase()
}

export async function runQuality(
  services: HostServices, config: Config, exec: ToolRunContext, operation: QualityOperation, args: string[],
): Promise<QualityToolResult> {
  const agent = exec.agent
  if (!agent?.session) return qualityResult(operation, '', { reason: `uml_${operation} requires a live DSH session` })
  let root = services.workingDirectory.get(agent.session)
  const fail = (reason: string, exitCode: number | null = null, extra: Partial<QualityToolResult> = {}) =>
    qualityResult(operation, root, { ...extra, exitCode, reason })
  try {
    const prepared = await prepareConfinedCommand(
      services, agent, exec.signal,
      () => [...binaryArgv(config), 'quality', operation, ...args],
      (refusal, current) => refusal === 'read-only'
        ? `read-only sandbox: uml_${operation} writes quality snapshots. Switch the session to workspace-write to run it; no elevation was attempted.`
        : refusal === 'invalid-policy' ? 'Invalid authoritative sandbox policy; no binary was started'
        : `Sandbox policy changed during preparation (${current?.mode}); run uml_${operation} again under the current mode`,
    )
    root = prepared.root
    if (prepared.command === undefined) return fail(prepared.reason)
    const output = await spawnCommand(services, prepared.command.argv, root, exec.signal)
    if ('reason' in output) return fail(output.reason)
    const { signal: terminationSignal, outputError, exitCode } = output
    const denied = prepared.command.confined && confinementError(prepared.command.confined, exitCode, output.stderr)
    if (denied) return fail(denied.reason, exitCode)
    if (outputError) return fail(`quality ${operation} ${outputError}${terminationSignal ? `; terminated by ${terminationSignal}` : ''}`, exitCode)
    if (terminationSignal) return fail(`quality ${operation} terminated by ${terminationSignal}`, exitCode)

    let parsed
    try { parsed = parseQualityResult(output.stdout.trim()) } catch (error) {
      return fail(`uml-viewer quality ${operation} printed no valid version-1 record (${error instanceof Error ? error.message : String(error)})`, exitCode)
    }
    if (parsed.operation !== operation) return fail(`uml-viewer quality ${operation} returned a record for ${parsed.operation}`, exitCode)
    if (normRoot(parsed.projectRoot) !== normRoot(root)) return fail(`uml-viewer quality ${operation} returned projectRoot ${parsed.projectRoot}, not ${root}`, exitCode)
    if (exitCode === null || parsed.exitCode !== exitCode) return fail(`uml-viewer quality ${operation} reported exit ${parsed.exitCode} but exited ${exitCode ?? 'without a code'}`, exitCode)
    if (exec.signal.aborted) return fail(`quality ${operation} was interrupted`, exitCode, { ...parsed, validResult: false })
    const tail = parsed.reason === null && !parsed.validResult ? stderrTail(output.stderr) : null
    return tail === null ? parsed : fail(`uml-viewer quality ${operation} failed (exit ${exitCode})\n${tail}`, exitCode, parsed)
  } catch (error) {
    return fail(error instanceof Error ? error.message : String(error))
  }
}
