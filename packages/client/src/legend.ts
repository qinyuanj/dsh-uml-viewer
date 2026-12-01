import type { LegendRow, LegendSample, SceneFrame } from '@dsh-uml-viewer/contracts'
import type { PanelLayout } from './layout.js'
import { ENGLISH_TEXT, type PanelText } from './locale.js'
import type { MoreMenuEntry } from './more-menu.js'
import { bindEscape, el } from './popover.js'
import { resolveTheme, type Theme } from './theme.js'

export const LEGEND_STYLE = `
.dsh-uml-legend { box-sizing: border-box; flex-direction: column; min-height: 0; overflow: auto; overscroll-behavior: contain; color: var(--dsw-alias-label-primary); font: 12px/1.5 var(--dsw-font-family, system-ui); }
.dsh-uml-legend[hidden], .dsh-uml-viewer-panel[data-layout=docked] .dsh-uml-legend[hidden] { display: none; }
.dsh-uml-legend[data-mode=popover][data-open=true] { display: flex; pointer-events: auto; position: absolute; z-index: 40; top: 8px; left: 8px; right: 8px; max-height: calc(100% - 16px); padding: 8px 12px 12px; border: 1px solid var(--dsw-alias-border-l2); border-radius: 6px; background: var(--dsw-alias-bg-overlay); box-shadow: var(--dsw-shadow-lv2, 0 4px 16px rgb(0 0 0 / 20%)); }
.dsh-uml-viewer-panel[data-layout=docked] .dsh-uml-viewer-canvas-row { flex-direction: column; }
.dsh-uml-viewer-panel[data-layout=docked] .dsh-uml-legend { display: flex; flex: 0 0 auto; width: 100%; max-height: 45%; padding: 6px 12px 8px; border-top: 1px solid var(--dsw-alias-border-l2); background: var(--dsw-alias-bg-layer-2); }
.dsh-uml-viewer-panel[data-layout=docked] .dsh-uml-legend-body { display: flex; flex-wrap: wrap; align-content: flex-start; gap: 0 24px; }
.dsh-uml-viewer-panel[data-layout=docked] .dsh-uml-legend-section { flex: 1 1 220px; max-width: 33%; }
.dsh-uml-viewer-panel[data-layout=docked] .dsh-uml-legend-header { margin-bottom: 2px; }
.dsh-uml-legend-header { flex: 0 0 auto; display: flex; align-items: center; gap: 8px; margin-bottom: 4px; }
.dsh-uml-legend-title { flex: 1 1 auto; margin: 0; font: inherit; font-weight: 600; }
.dsh-uml-legend-close { flex: 0 0 auto; appearance: none; border: 1px solid transparent; border-radius: 4px; padding: 0 6px; background: transparent; color: var(--dsw-alias-label-secondary); font: inherit; cursor: pointer; }
.dsh-uml-legend-close:hover { background: var(--dsw-alias-interactive-bg-hover); color: var(--dsw-alias-label-primary); }
.dsh-uml-legend-close:focus-visible { outline: var(--dsw-focus-ring-width, 2px) solid var(--dsw-focus-ring-color, var(--dsw-alias-state-business-primary)); outline-offset: 1px; }
.dsh-uml-legend-body { flex: 1 1 auto; min-height: 0; }
.dsh-uml-legend-section { margin: 0 0 8px; }
.dsh-uml-legend-section-title { margin: 0 0 2px; font: inherit; font-weight: 600; color: var(--dsw-alias-label-secondary); }
.dsh-uml-legend-rows { margin: 0; padding: 0; list-style: none; }
.dsh-uml-legend-row { display: flex; align-items: flex-start; gap: 8px; padding: 1px 0; }
.dsh-uml-legend-mark { flex: 0 0 auto; display: flex; align-items: center; gap: 2px; height: 18px; }
.dsh-uml-legend-mark span { display: block; box-sizing: border-box; }
.dsh-uml-legend-label { flex: 1 1 auto; min-width: 0; overflow-wrap: anywhere; }
`

export interface LegendOptions { text?: PanelText; theme?: () => Theme; onDone?: () => void; onVisibilityChange?: () => void }
export interface Legend {
  readonly element: HTMLElement; render(frame: SceneFrame | null): void; setLayout(layout: PanelLayout): void
  isResident(): boolean; show(): void; open(): void; close(): void; isOpen(): boolean; dispose(): void
}

let counter = 0

export function mountLegend(host: HTMLElement, options: LegendOptions = {}): Legend {
  const text = options.text ?? ENGLISH_TEXT
  const doc = host.ownerDocument
  const themeOf = options.theme ?? (() => resolveTheme(element))
  const titleId = `dsh-uml-viewer-legend-${++counter}`
  const element = el(doc, 'section', 'dsh-uml-legend')
  element.setAttribute('role', 'region')
  element.setAttribute('aria-labelledby', titleId)
  element.hidden = true
  const header = el(doc, 'div', 'dsh-uml-legend-header')
  const title = el(doc, 'h2', 'dsh-uml-legend-title')
  title.id = titleId
  const closeButton = el(doc, 'button', 'dsh-uml-legend-close', '×')
  closeButton.type = 'button'
  header.append(title, closeButton)
  const body = el(doc, 'div', 'dsh-uml-legend-body')
  element.append(header, body)
  host.appendChild(element)

  let layout: PanelLayout = 'drawer'
  let open = false
  let dismissed = false
  let dimAlpha = 70
  let frame: SceneFrame | null = null
  let legendSignature = ''

  const mark = (sample: LegendSample, theme: Theme): HTMLElement => {
    const holder = el(doc, 'span', 'dsh-uml-legend-mark')
    holder.dataset.kind = sample.kind
    holder.setAttribute('aria-hidden', 'true')
    const chip = (styles: Record<string, string | null>): void => {
      const part = doc.createElement('span')
      for (const [k, v] of Object.entries(styles)) if (v !== null) (part.style as unknown as Record<string, string>)[k] = v
      holder.appendChild(part)
    }
    const opacity = (dimmed: boolean): string | null => (dimmed && dimAlpha < 255 ? String(dimAlpha / 255) : null)
    const color = (c: { role: string; grade?: number | null; ratio?: number | null }) => theme.frame(c.role, c.grade, c.ratio)
    if (sample.kind === 'box') {
      chip({ width: '26px', height: '16px', borderWidth: '2px', borderStyle: 'solid',
        borderRadius: sample.shape === 'oval' ? '50%' : '3px', background: color(sample.fill),
        borderColor: color(sample.stroke), opacity: opacity(sample.dimmed) })
    } else if (sample.kind === 'line') {
      chip({ width: '26px', height: '0', borderTopWidth: '2px', borderTopStyle: 'solid',
        borderTopColor: color(sample.stroke), opacity: opacity(sample.dimmed) })
    } else if (sample.kind === 'dot') {
      chip({ width: '12px', height: '12px', borderRadius: '50%', background: color(sample.fill) })
    } else if (sample.kind === 'ramp') {
      for (const stop of sample.stops) chip({ width: '12px', height: '16px', borderRadius: '2px', background: color(stop) })
    }
    return holder
  }

  const row = (entry: LegendRow, theme: Theme): HTMLElement => {
    const item = el(doc, 'li', 'dsh-uml-legend-row')
    item.dataset.row = entry.id
    item.append(mark(entry.sample, theme), el(doc, 'span', 'dsh-uml-legend-label', entry.label))
    return item
  }

  const hasRows = (): boolean => (frame?.legend.sections.length ?? 0) > 0
  const apply = (): void => {
    const wasHidden = element.hidden
    element.dataset.mode = layout === 'docked' ? 'docked' : 'popover'
    element.dataset.open = String(open && layout !== 'docked')
    element.hidden = !hasRows() || (layout === 'docked' ? dismissed : !open)
    closeButton.hidden = false
    if (element.hidden !== wasHidden) options.onVisibilityChange?.()
  }

  const paint = (): void => {
    const theme = themeOf()
    dimAlpha = frame?.style.dimAlpha ?? dimAlpha
    body.replaceChildren()
    for (const section of frame?.legend.sections ?? []) {
      const group = el(doc, 'section', 'dsh-uml-legend-section')
      group.dataset.section = section.id
      const rows = el(doc, 'ul', 'dsh-uml-legend-rows')
      for (const entry of section.rows) rows.appendChild(row(entry, theme))
      group.append(el(doc, 'h3', 'dsh-uml-legend-section-title', section.title), rows)
      body.appendChild(group)
    }
    apply()
  }

  const label = (): void => {
    title.textContent = text.t('legend.title')
    closeButton.setAttribute('aria-label', text.t('legend.close'))
    closeButton.title = text.t('legend.close')
  }
  const close = (): void => { if (!open) return; open = false; apply(); if (layout !== 'docked') options.onDone?.() }
  const onClose = (): void => {
    if (layout === 'docked') { if (dismissed) return; dismissed = true; apply(); options.onDone?.(); return }
    close()
  }
  const show = (): void => { if (layout === 'docked') dismissed = false; else open = true; apply() }

  const themeRoot = doc.body as HTMLElement | null
  const Observer = doc.defaultView?.MutationObserver
  const observer = themeRoot && Observer ? new Observer(() => { if (hasRows()) paint() }) : null
  observer?.observe(themeRoot as HTMLElement, { attributes: true, attributeFilter: ['data-ds-dark-theme', 'data-theme'] })
  closeButton.addEventListener('click', onClose)
  const unEscape = bindEscape(element, () => open && layout !== 'docked', close)
  label(); paint()
  const stopText = text.subscribe(label)
  return {
    element,
    render(next) {
      const sig = next === null ? '' : JSON.stringify(next.legend)
      const changed = sig !== legendSignature || (next?.style.dimAlpha ?? dimAlpha) !== dimAlpha
      legendSignature = sig; frame = next
      if (changed) paint(); else apply()
    },
    setLayout(next) { if (next !== layout) { layout = next; apply() } },
    isResident: () => layout === 'docked' && !dismissed,
    show, open: show, close,
    isOpen: () => open && layout !== 'docked',
    dispose() { stopText(); observer?.disconnect(); closeButton.removeEventListener('click', onClose); unEscape(); element.remove() },
  }
}

export function legendEntries(legend: Legend, text: PanelText): MoreMenuEntry[] {
  return legend.isResident() ? [] : [{ id: 'legend', label: () => text.t('legend.title'), run: () => legend.show() }]
}
