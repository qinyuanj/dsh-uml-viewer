import { describe, expect, it, vi } from 'vitest'
import { legendEntries, mountLegend } from '../src/legend.js'
import { ENGLISH_TEXT } from '../src/locale.js'
import { resolveTheme } from '../src/theme.js'
import { Element, makeDocument } from './dom.js'
import { DARK_TOKENS, fakeCanvas } from './fakes.js'
import { golden } from './frames.js'

const chinese = golden('root')
const frame = {
  ...chinese,
  legend: {
    sections: chinese.legend.sections.map(s => ({
      ...s,
      rows: s.rows.map(r => r.id === 'no-data' ? { ...r, label: 'No data' } : r),
    })),
  },
}

describe('legend', () => {
  it('renders popover vs docked resident modes, localized labels, theme swatches, and dismiss/reopen', () => {
    const doc = makeDocument()
    const host = new Element('div', doc)
    const onDone = vi.fn()
    const theme = () => resolveTheme(fakeCanvas({ tokens: DARK_TOKENS, dark: true }))
    const legend = mountLegend(host as unknown as HTMLElement, { theme, onDone })
    const el = legend.element as unknown as Element

    legend.render(frame)
    expect(el.hidden).toBe(true)
    expect(legend.isResident()).toBe(false)
    expect(legendEntries(legend, ENGLISH_TEXT)).toHaveLength(1)

    legend.show()
    expect(el.hidden).toBe(false)
    expect(legend.isOpen()).toBe(true)
    expect(el.descendants().some(n => n.dataset.row === 'class-box')).toBe(true)

    el.fire('keydown', { key: 'Escape', isComposing: false })
    expect(legend.isOpen()).toBe(false)
    expect(onDone).toHaveBeenCalled()

    legend.setLayout('docked')
    expect(legend.isResident()).toBe(true)
    expect(el.hidden).toBe(false)
    expect(legendEntries(legend, ENGLISH_TEXT)).toEqual([])

    el.descendants().find(n => n.className === 'dsh-uml-legend-close')!.fire('click')
    expect(legend.isResident()).toBe(false)
    expect(el.hidden).toBe(true)

    legend.render(chinese)
    legend.show()
    expect(el.descendants().find(n => n.dataset.row === 'no-data')?.descendants().some(c => /[\u3400-\u9fff]/.test(c.textContent))).toBe(true)
    legend.dispose()
  })
})
