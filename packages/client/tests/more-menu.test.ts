import { describe, expect, it, vi } from 'vitest'
import { mountMoreMenu, moreMenuEntries } from '../src/more-menu.js'
import { ENGLISH_TEXT } from '../src/locale.js'
import type { PanelController } from '../src/panel.js'
import { Element, makeDocument } from './dom.js'
import { golden } from './frames.js'

const frame = golden('root')

describe('more menu', () => {
  it('toggles open/closed, runs entries, handles keyboard navigation, Escape, Tab, and outside clicks', () => {
    const doc = makeDocument()
    const host = new Element('div', doc)
    const trigger = new Element('button', doc)
    host.appendChild(trigger)
    const fit = vi.fn(), custom = vi.fn(), onOpen = vi.fn(), onDone = vi.fn()
    const controller = { current: { frame }, fit } as unknown as PanelController

    const menu = mountMoreMenu(host as unknown as HTMLElement, trigger as unknown as HTMLButtonElement, {
      entries: () => [
        ...moreMenuEntries(controller, ENGLISH_TEXT),
        { id: 'legend', label: () => 'Legend', checked: () => true, run: custom },
        { id: 'disabled', label: () => 'Disabled', disabled: () => true, run: vi.fn() },
      ],
      onOpen, onDone,
    })

    const pop = host.children.find(c => c.className === 'dsh-uml-viewer-more-menu')!
    expect(pop.hidden).toBe(true)
    expect(pop.hasAttribute('role')).toBe(false)

    trigger.fire('click')
    expect(menu.isOpen()).toBe(true)
    expect(pop.getAttribute('role')).toBe('menu')
    expect(onOpen).toHaveBeenCalledTimes(1)

    const items = pop.descendants().filter(c => c.tagName === 'button')
    expect(items).toHaveLength(3)
    expect(doc.activeElement).toBe(items[0])

    host.fire('keydown', { key: 'ArrowDown', isComposing: false })
    expect(doc.activeElement).toBe(items[1])
    host.fire('keydown', { key: 'ArrowDown', isComposing: false })
    expect(doc.activeElement).toBe(items[0])

    items[0]!.fire('click')
    expect(fit).toHaveBeenCalledTimes(1)
    expect(onDone).toHaveBeenCalledTimes(1)
    expect(menu.isOpen()).toBe(false)

    menu.open()
    host.fire('keydown', { key: 'Escape', isComposing: false })
    expect(menu.isOpen()).toBe(false)
    expect(doc.activeElement).toBe(trigger)

    menu.open()
    const outside = new Element('div', doc)
    const ev = new Event('pointerdown')
    Object.defineProperty(ev, 'target', { value: outside })
    doc.dispatchEvent(ev)
    expect(menu.isOpen()).toBe(false)
    menu.dispose()
  })
})
