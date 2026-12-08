import { describe, expect, it, vi } from 'vitest'
import { translate, type PanelText } from '../src/locale.js'
import { PanelViews, TOOL_NAMES, TOOL_TEXT_KEYS, toolRow, type ToolViewProps } from '../src/tool-views.js'
import type { OverlayController } from '../src/overlays.js'

vi.mock('react', () => ({ createElement: vi.fn(), useEffect: vi.fn(), useState: () => [{}, () => {}] }))

const en: PanelText = { language: 'en', t: (k, p) => translate('en', k, p), subscribe: () => () => {} }
const result = (record: unknown, args: Record<string, unknown> = {}): ToolViewProps => ({
  phase: 'result', sessionId: 'session-a',
  block: {
    args: { value: k => args[k], text: k => typeof args[k] === 'string' ? args[k] as string : undefined },
    content: [{ type: 'text', text: JSON.stringify(record) }], isError: false,
  },
})

describe('tool views', () => {
  it('formats quality, IR, and display tool rows and wires PanelViews locate/open actions', async () => {
    expect(TOOL_NAMES).toEqual(['uml_crap', 'uml_mutate', 'uml_dry', 'uml_ir', 'uml_display'])
    expect(TOOL_TEXT_KEYS.length).toBeGreaterThan(0)
    for (const key of TOOL_TEXT_KEYS) {
      expect(translate('en', key), `missing English translation: ${key}`).not.toBe(key)
      expect(translate('zh', key), `missing Chinese translation: ${key}`).not.toBe(key)
    }

    const mut = toolRow('uml_mutate', result({
      version: 1, operation: 'mutate', projectRoot: 'D:/p', exitCode: 0, validResult: true, crapScope: null, configured: true, tool: 'mutator', reason: null,
    }, { targets: ['src/a.ts', 'src/b.ts'] }), en, () => {})
    expect(mut.state).toBe('ok')
    expect(mut.details).toContainEqual({ label: 'Targets', value: 'src/a.ts\nsrc/b.ts' })

    const irFail = toolRow('uml_ir', result({
      version: 1, operation: 'ir', projectRoot: 'D:/p', exitCode: 1, validResult: false, crapScope: null, configured: false,
      tool: 'uml-viewer', status: 'error', reason: 'bad policy', stdout: '', stderr: 'err', truncated: false,
    }), en, () => {})
    expect(irFail.state).toBe('invalid')

    const onOpen = vi.fn()
    const disp = toolRow('uml_display', result({
      version: 1, operation: 'display', projectRoot: 'D:/p', path: 'diagram.edn', exitCode: null, validResult: true,
      crapScope: null, configured: false, tool: 'uml-viewer', status: 'ok', reason: null, target: { id: ':core', kind: 'component' },
    }), en, onOpen)
    expect(disp.state).toBe('ok')
    expect(disp.action).not.toBeNull()
    disp.action!.run()
    expect(onOpen).toHaveBeenCalledWith(':core')

    const opened = vi.fn(), located = vi.fn(async () => {})
    const views = new PanelViews(opened)
    const overlay = { locate: located } as unknown as OverlayController
    views.attach('session-a', overlay)
    views.shown('session-a')
    views.viewInPanel('session-a', ':core')
    expect(opened).toHaveBeenCalledTimes(1)
    expect(located).toHaveBeenCalledWith(':core')
    views.detach('session-a', overlay)
  })
})
