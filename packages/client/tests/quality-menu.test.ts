import { afterEach, describe, expect, it, vi } from 'vitest'
import type { PanelAck, PanelAction } from '@dsh-uml-viewer/contracts'
import { mountQualityMenu } from '../src/requests.js'
import { Element, makeDocument } from './dom.js'
import { golden } from './frames.js'

afterEach(() => vi.unstubAllGlobals())

describe('quality right-click menu', () => {
  it('opens on right-clicking a class, sends quality/omit actions, and hides on Escape or outside click', async () => {
    const doc = makeDocument()
    vi.stubGlobal('document', doc)
    const host = new Element('div', doc)
    const canvas = new Element('canvas', doc)
    host.appendChild(canvas)
    const frame = golden('root')
    const cls = frame.world.find(i => i.kind === 'class' && i.shape !== 'oval')!
    if (cls.kind !== 'class') throw new Error('expected class')
    const actions: PanelAction[] = []
    const reports: (string | null)[] = []
    let ack: PanelAck = { accepted: true, reason: null }
    const dispose = mountQualityMenu(host as unknown as HTMLElement, canvas as unknown as HTMLCanvasElement, {
      frame: () => frame,
      send: async a => { actions.push(a); return ack },
      report: r => reports.push(typeof r === 'function' ? r() : r),
    })

    const menu = host.children.find(c => c.className === 'dsh-uml-quality-menu')!
    expect(menu.hidden).toBe(true)
    expect(menu.hasAttribute('role')).toBe(false)

    const sx = ((cls.rect.x + cls.rect.w / 2 - frame.camera.x) * frame.camera.zoom) * (800 / frame.viewport.width)
    const sy = ((cls.rect.y + cls.rect.h / 2 - frame.camera.y) * frame.camera.zoom) * (600 / frame.viewport.height)
    canvas.fire('contextmenu', { offsetX: sx, offsetY: sy })
    expect(menu.hidden).toBe(false)
    expect(menu.getAttribute('role')).toBe('menu')

    menu.children[0]!.fire('click')
    await new Promise(r => setImmediate(r))
    expect(actions[0]).toEqual({ action: 'quality-request', request: 'refresh-crap', id: cls.id })
    expect(menu.hidden).toBe(true)

    ack = { accepted: false, reason: 'busy' }
    canvas.fire('contextmenu', { offsetX: sx, offsetY: sy })
    menu.children[3]!.fire('click')
    await new Promise(r => setImmediate(r))
    expect(actions[1]).toEqual({ action: 'omit', id: cls.id })
    expect(reports.at(-1)).toBe('busy')

    canvas.fire('contextmenu', { offsetX: sx, offsetY: sy })
    host.fire('keydown', { key: 'Escape', isComposing: false })
    expect(menu.hidden).toBe(true)
    canvas.fire('contextmenu', { offsetX: sx, offsetY: sy })
    expect(menu.hidden).toBe(false)
    expect(menu.getAttribute('role')).toBe('menu')
    canvas.fire('pointerdown')
    expect(menu.hidden).toBe(true)
    expect(menu.hasAttribute('role')).toBe(false)
    dispose()
  })
})
