import { createElement as h, useEffect, useRef, useState } from 'react'
import type { CardItem, FrameColor, SourceModel } from '@dsh-uml-viewer/contracts'
import { OverlayController, type OverlaySnapshot } from './overlays.js'
import { clampDockWidth, DOCK_RESIZE_STEP } from './layout.js'
import { resolveTheme, type Theme } from './theme.js'
import { ENGLISH_TEXT, type PanelText } from './locale.js'
import {
  indexSourceLines, SOURCE_LINE_SOFT_LIMIT, sourceLineText, tokenizeSourceLine, type SourceToken,
} from './source-tokens.js'

function textOf(controller: OverlayController): PanelText {
  return (controller as Partial<OverlayController>).text ?? ENGLISH_TEXT
}

function useKeepFocus(ref: { current: HTMLElement | null }): void {
  useEffect(() => {
    const element = ref.current
    const active = element?.ownerDocument.activeElement
    if (element && (!active || active === element.ownerDocument.body)) element.focus({ preventScroll: true })
  }, [])
}

export function roleStyle(color: FrameColor, theme: Theme = resolveTheme(document.body)): string {
  return theme.frame(color.role, color.grade, color.ratio)
}

export const OVERLAY_STYLE = `
.dsh-uml-overlay-root { position: absolute; inset: 0; pointer-events: none; font: 12px/1.5 var(--dsw-font-family, system-ui); color: var(--dsw-alias-label-primary); }
.dsh-uml-overlay-root button { font: inherit; color: inherit; background: transparent; border: 1px solid var(--dsw-alias-border-l2); border-radius: 4px; padding: 4px 8px; text-align: left; cursor: pointer; transition: background-color 120ms ease; }
.dsh-uml-overlay-root button:hover { background: var(--dsw-alias-interactive-bg-hover); }
.dsh-uml-overlay-root button:focus-visible { outline: 2px solid var(--dsw-alias-state-business-primary); outline-offset: 1px; }
.dsh-uml-drawer { pointer-events: auto; position: absolute; left: 0; right: 0; bottom: 0; height: 50%; z-index: 2; box-sizing: border-box; display: flex; flex-direction: column; border-top: 1px solid var(--dsw-alias-border-l2); background: var(--dsw-alias-bg-layer-2); box-shadow: var(--dsw-shadow-lv2, 0 -4px 16px rgb(0 0 0 / 16%)); overflow: hidden; }
.dsh-uml-viewer-panel[data-layout=docked] .dsh-uml-drawer { top: 0; left: auto; height: auto; width: var(--dsh-uml-dock-width, clamp(420px, 42%, 680px)); border-top: 0; border-left: 1px solid var(--dsw-alias-border-l2); }
.dsh-uml-dock-resizer { display: none; }
.dsh-uml-viewer-panel[data-layout=docked] .dsh-uml-dock-resizer { display: block; position: absolute; top: 0; bottom: 0; left: 0; width: 6px; z-index: 5; cursor: col-resize; touch-action: none; }
.dsh-uml-viewer-panel[data-layout=docked] .dsh-uml-dock-resizer::after { content: ''; position: absolute; top: 0; bottom: 0; left: 0; width: 2px; background: transparent; transition: background-color 120ms ease; }
.dsh-uml-viewer-panel[data-layout=docked] .dsh-uml-dock-resizer:hover::after,
.dsh-uml-viewer-panel[data-layout=docked] .dsh-uml-dock-resizer:focus-visible::after,
.dsh-uml-viewer-panel[data-layout=docked] .dsh-uml-dock-resizer[data-resizing=true]::after { background: var(--dsw-alias-state-business-primary); }
.dsh-uml-viewer-panel[data-layout=docked] .dsh-uml-dock-resizer:focus-visible { outline: none; }
.dsh-uml-window-header { flex-shrink: 0; display: flex; align-items: center; gap: 8px; padding: 8px 12px; border-bottom: 1px solid var(--dsw-alias-border-l2); background: var(--dsw-alias-bg-layer-3); user-select: none; }
.dsh-uml-window-header strong { flex: 1; min-width: 0; overflow-wrap: anywhere; font-size: 13px; }
.dsh-uml-window-header button { min-width: 24px; text-align: center; padding: 2px 6px; }
.dsh-uml-card-scroll { flex: 1; min-height: 0; overflow: auto; overscroll-behavior: contain; position: relative; }
.dsh-uml-card-plan { position: relative; min-width: 560px; font: 12px/18px "UML Viewer Sarasa", monospace; }
.dsh-uml-card-row { position: absolute; left: 0; right: 0; overflow: hidden; }
.dsh-uml-card-row[data-stripe=true] { background: var(--dsw-alias-bg-layer-3); }
.dsh-uml-card-row button { border: 0; padding: 0; border-radius: 0; width: 100%; height: 100%; position: relative; font: inherit; }
.dsh-uml-card-row button:hover { background: var(--dsw-alias-interactive-bg-hover); }
.dsh-uml-card-text,.dsh-uml-card-cell { position: absolute; top: 0; height: 100%; white-space: nowrap; }
.dsh-uml-card-cell { font-variant-numeric: tabular-nums; }
.dsh-uml-card-text { overflow: hidden; }
.dsh-uml-card-bar { position: absolute; bottom: 0; height: 3px; background: var(--dsw-alias-border-l2); }
.dsh-uml-card-bar span { display: block; height: 100%; }
.dsh-uml-source-scroll { flex: 1; min-height: 0; overflow: auto; overscroll-behavior: contain; font: 13px/20px "UML Viewer Sarasa", monospace; }
.dsh-uml-source-line { display: flex; min-width: max-content; height: 20px; white-space: pre; background: transparent; border: 0; border-radius: 0; }
.dsh-uml-source-line[data-marked=true] { background: color-mix(in srgb, var(--dsw-alias-state-business-primary) 10%, transparent); box-shadow: inset 3px 0 0 var(--dsw-alias-state-business-primary); }
.dsh-uml-source-gutter { position: sticky; left: 0; flex: 0 0 52px; text-align: right; box-sizing: border-box; padding-right: 12px; user-select: none; color: var(--dsw-alias-label-tertiary); background: var(--dsw-alias-bg-module-platform, var(--dsw-alias-bg-layer-3)); font-variant-numeric: tabular-nums; }
.dsh-uml-source-line[data-marked=true] .dsh-uml-source-gutter { background: color-mix(in srgb, var(--dsw-alias-state-business-primary) 10%, var(--dsw-alias-bg-module-platform, var(--dsw-alias-bg-layer-3))); box-shadow: inset 3px 0 0 var(--dsw-alias-state-business-primary); }
.dsh-uml-source-line code { font: inherit; padding-right: 16px; background: transparent; border: 0; border-radius: 0; }
.dsh-uml-source-line [data-token] { background: transparent; border: 0; border-radius: 0; }
.dsh-uml-source-line ::selection { background: var(--dsw-alias-state-business-tertiary); }
.dsh-uml-source-line [data-token=keyword] { color: var(--dsw-alias-state-business-primary); }
.dsh-uml-source-line [data-token=string] { color: var(--dsw-alias-state-warn-hover, #b45309); }
body[data-ds-dark-theme] .dsh-uml-source-line [data-token=string],
[data-theme="dark"] .dsh-uml-source-line [data-token=string] { color: var(--dsw-alias-state-warn-primary); }
.dsh-uml-source-line [data-token=comment] { color: var(--dsw-alias-label-tertiary); }
.dsh-uml-overlay-root button.dsh-uml-source-expand { margin-left: 8px; padding: 0 6px; height: 18px; line-height: 16px; font-size: 11px; vertical-align: middle; color: var(--dsw-alias-state-business-primary); background: var(--dsw-alias-bg-layer-3); border: 1px solid var(--dsw-alias-border-l2); border-radius: 3px; }
.dsh-uml-overlay-root button.dsh-uml-source-expand:hover { background: var(--dsw-alias-interactive-bg-hover); }
.dsh-uml-overlay-failure { pointer-events: auto; position: absolute; bottom: 8px; left: 12px; padding: 4px 8px; border: 1px solid var(--dsw-alias-border-l2); border-radius: 4px; background: var(--dsw-alias-bg-layer-2); color: var(--dsw-alias-state-error-primary); box-shadow: var(--dsw-shadow-lv2, 0 2px 8px rgb(0 0 0 / 16%)); }
@media (max-width: 600px) { .dsh-uml-card,.dsh-uml-source { left: 0; max-width: 100%; } }
`

function CardRow({ item, id, controller, theme }: { item: CardItem; id: string; controller: OverlayController; theme: Theme }): unknown {
  const contents = [
    item.swatch ? h('span', { key: 'swatch', style: { position: 'absolute', left: 16, top: 4, width: 10,
      height: item.h - 8, background: roleStyle(item.swatch, theme) } }) : null,
    item.text === null ? null : h('span', { key: 'text', className: 'dsh-uml-card-text', style: {
      left: item.x, right: item.clipRight === null ? 0 : undefined,
      width: item.clipRight === null ? undefined : item.clipRight - item.x,
      color: roleStyle(item.color, theme), fontSize: item.titleFont ? 16 : 12,
    } }, item.text),
    ...item.cells.map((cell, n) => h('span', { key: `cell-${n}`, className: 'dsh-uml-card-cell', title: cell.tip ?? undefined,
      style: { left: cell.left, width: cell.right - cell.left, textAlign: cell.center ? 'center' : 'right',
        color: roleStyle(cell.color, theme) } }, cell.text)),
    ...item.bars.map((bar, n) => h('span', { key: `bar-${n}`, className: 'dsh-uml-card-bar',
      style: { left: bar.left, width: bar.right - bar.left } }, h('span', {
      style: { width: `${bar.fraction * 100}%`, background: roleStyle(bar.color, theme) },
    }))),
  ]
  return h('div', { className: 'dsh-uml-card-row', 'data-stripe': item.stripe,
    style: { top: item.y, height: item.h } }, item.clickable ? h('button', {
    type: 'button', 'data-member': item.opName ?? undefined, 'data-rel': item.rel ?? undefined,
    'data-card-module': item.module ? '' : undefined,
    'aria-label': item.text ?? item.opName ?? textOf(controller).t('card.member'),
    onClick: () => { void (item.rel ? controller.locate(item.rel) : controller.openSource(id, item.opName ?? undefined)) },
  }, ...contents) : contents)
}

function DockResizer({ text }: { text: PanelText }): unknown {
  const drag = useRef<{ panel: HTMLElement; rect: DOMRect } | null>(null)
  const panelOf = (element: HTMLElement): HTMLElement | null =>
    element.closest?.<HTMLElement>('.dsh-uml-viewer-panel') ?? null
  const stop = (element: HTMLElement, pointerId?: number): void => {
    drag.current = null
    delete element.dataset.resizing
    if (typeof pointerId === 'number' && element.hasPointerCapture?.(pointerId)) {
      element.releasePointerCapture?.(pointerId)
    }
  }
  return h('div', {
    className: 'dsh-uml-dock-resizer',
    role: 'separator',
    'aria-orientation': 'vertical',
    'aria-label': text.t('drawer.resize'),
    title: text.t('drawer.resize.title'),
    tabIndex: 0,
    onPointerDown: (event: PointerEvent & { currentTarget: HTMLElement }) => {
      if (event.button !== undefined && event.button !== 0) return
      const panel = panelOf(event.currentTarget)
      if (!panel) return
      event.preventDefault()
      event.stopPropagation()
      drag.current = { panel, rect: panel.getBoundingClientRect() }
      event.currentTarget.dataset.resizing = 'true'
      if (typeof event.pointerId === 'number') {
        try { event.currentTarget.setPointerCapture?.(event.pointerId) } catch {}
      }
    },
    onPointerMove: (event: PointerEvent) => {
      const state = drag.current
      if (!state) return
      const next = clampDockWidth(state.rect.width, state.rect.right - event.clientX)
      state.panel.style.setProperty('--dsh-uml-dock-width', `${next}px`)
    },
    onPointerUp: (event: PointerEvent & { currentTarget: HTMLElement }) => stop(event.currentTarget, event.pointerId),
    onPointerCancel: (event: PointerEvent & { currentTarget: HTMLElement }) => stop(event.currentTarget, event.pointerId),
    onDoubleClick: (event: MouseEvent & { currentTarget: HTMLElement }) => {
      panelOf(event.currentTarget)?.style.removeProperty('--dsh-uml-dock-width')
    },
    onKeyDown: (event: KeyboardEvent & { currentTarget: HTMLElement }) => {
      const panel = panelOf(event.currentTarget)
      if (!panel) return
      if (event.key === 'Home' || event.key === 'Enter') {
        event.preventDefault()
        panel.style.removeProperty('--dsh-uml-dock-width')
        return
      }
      if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return
      event.preventDefault()
      const rect = panel.getBoundingClientRect()
      const current = event.currentTarget.parentElement?.getBoundingClientRect().width ?? 420
      const next = clampDockWidth(rect.width, current + (event.key === 'ArrowLeft' ? DOCK_RESIZE_STEP : -DOCK_RESIZE_STEP))
      panel.style.setProperty('--dsh-uml-dock-width', `${next}px`)
    },
  })
}

export function ClassCard({ state, controller, theme = resolveTheme(document.body) }: { state: OverlaySnapshot; controller: OverlayController; theme?: Theme }): unknown {
  const model = state.card
  const scrollRef = useRef<HTMLElement | null>(null)
  const nativeScrolling = useRef(false)
  const optimisticScroll = useRef<number | null>(null)
  const scrollTimer = useRef<ReturnType<typeof setTimeout> | null>(null)
  const resizeTimer = useRef<ReturnType<typeof setTimeout> | null>(null)
  const [width, setWidth] = useState(624)
  useKeepFocus(scrollRef)
  useEffect(() => {
    const element = scrollRef.current
    if (!element || !model) return
    if (optimisticScroll.current !== null && Math.abs(model.scroll - optimisticScroll.current) <= 0.5) {
      optimisticScroll.current = null
    }
    if (!nativeScrolling.current && optimisticScroll.current === null) element.scrollTop = model.scroll
  }, [model])
  useEffect(() => {
    const element = scrollRef.current
    if (!element) return
    const measure = (immediate: boolean) => {
      const next = Math.max(560, element.clientWidth - 16)
      const changed = controller.setCardGeometry({ width: next, viewHeight: element.clientHeight })
      setWidth(next)
      if (!changed) return
      if (resizeTimer.current !== null) {
        clearTimeout(resizeTimer.current)
        resizeTimer.current = null
      }
      if (immediate) void controller.refresh()
      else resizeTimer.current = setTimeout(() => { resizeTimer.current = null; void controller.refresh() }, 60)
    }
    const wheel = (event: WheelEvent) => {
      if (event.shiftKey || Math.abs(event.deltaX) > Math.abs(event.deltaY)) return
      const step = Math.sign(event.deltaY)
      if (step === 0) return
      event.preventDefault()
      event.stopPropagation()
      if (scrollTimer.current !== null) {
        clearTimeout(scrollTimer.current)
        scrollTimer.current = null
      }
      nativeScrolling.current = false
      const before = element.scrollTop
      const maxScroll = Math.max(0, element.scrollHeight - element.clientHeight)
      const nextTop = Math.max(0, Math.min(maxScroll, before + step * 48))
      optimisticScroll.current = nextTop
      element.scrollTop = nextTop
      void controller.syncNativeScroll(before)
        .then(() => controller.scrollCard(step))
    }
    element.addEventListener('wheel', wheel, { passive: false })
    const observer = new ResizeObserver(() => measure(false))
    observer.observe(element)
    measure(true)
    return () => {
      observer.disconnect()
      element.removeEventListener('wheel', wheel)
      if (scrollTimer.current !== null) clearTimeout(scrollTimer.current)
      if (resizeTimer.current !== null) clearTimeout(resizeTimer.current)
    }
  }, [controller, model?.id])
  if (!model) return null
  const text = textOf(controller)
  return h('section', { className: 'dsh-uml-drawer dsh-uml-card', role: 'dialog', 'aria-label': text.t('card.label', { title: model.title }) },
    h(DockResizer, { text }),
    h('header', { className: 'dsh-uml-window-header' }, h('strong', null, model.title),
      h('button', { type: 'button', 'aria-label': text.t('card.close'), onClick: () => { void controller.closeCard() } }, '×')),
    h('div', { className: 'dsh-uml-card-scroll', ref: scrollRef, tabIndex: 0,
      onScroll: (event: { currentTarget: HTMLElement }) => {
        const offset = event.currentTarget.scrollTop
        if (optimisticScroll.current !== null && Math.abs(offset - optimisticScroll.current) <= 0.5) return
        optimisticScroll.current = null
        if (Math.abs(offset - model.scroll) > 0.5) {
          nativeScrolling.current = true
          if (scrollTimer.current !== null) clearTimeout(scrollTimer.current)
          scrollTimer.current = setTimeout(() => {
            nativeScrolling.current = false
            scrollTimer.current = null
            void controller.syncNativeScroll(offset)
          }, 100)
        }
      },
    }, h('div', { className: 'dsh-uml-card-plan', style: { width, height: model.contentHeight } },
      ...model.items.map((item, index) => h(CardRow, { key: index, item, id: model.id, controller, theme })))))
}

export const SOURCE_ROW_HEIGHT = 20
export const SOURCE_OVERSCAN_ROWS = 30
export const SOURCE_MAX_RENDERED_ROWS = 240
const SOURCE_DEFAULT_VIEW = 600

export function sourceRowWindow(rowCount: number, scrollTop: number, viewHeight: number): { start: number; end: number } {
  const top = Number.isFinite(scrollTop) ? Math.max(0, scrollTop) : 0
  const height = Number.isFinite(viewHeight) && viewHeight > 0 ? viewHeight : SOURCE_DEFAULT_VIEW
  const visible = Math.ceil(height / SOURCE_ROW_HEIGHT) + 1
  const first = Math.min(Math.floor(top / SOURCE_ROW_HEIGHT), Math.max(0, rowCount - visible))
  const start = Math.max(0, Math.min(rowCount, first - SOURCE_OVERSCAN_ROWS))
  const end = Math.min(rowCount, start + Math.min(SOURCE_MAX_RENDERED_ROWS, visible + 2 * SOURCE_OVERSCAN_ROWS))
  return { start, end }
}

function sourceJumpOffset(rowCount: number, line: number | null, viewHeight: number): number {
  if (line === null || rowCount <= 0) return 0
  const index = Math.max(0, Math.min(rowCount - 1, line - 1))
  return Math.max(0, index * SOURCE_ROW_HEIGHT - viewHeight / 4)
}

interface RenderedSourceLine {
  tokens: SourceToken[]
  truncatedChars: number
}

export function SourceView({ model, controller, back }: { model: SourceModel; controller: OverlayController; back: boolean }): unknown {
  const scrollRef = useRef<HTMLElement | null>(null)
  const text = textOf(controller)
  useKeepFocus(scrollRef)
  const cacheRef = useRef<{
    model: SourceModel
    lineStarts: Int32Array
    tokens: Map<string, RenderedSourceLine>
  } | null>(null)
  if (!cacheRef.current || cacheRef.current.model !== model) {
    cacheRef.current = {
      model,
      lineStarts: indexSourceLines(model.text),
      tokens: new Map(),
    }
  }
  const { lineStarts, tokens: tokenCache } = cacheRef.current
  const rowCount = lineStarts.length
  const [expandedLines, setExpandedLines] = useState<ReadonlySet<number>>(new Set())
  const initialTop = sourceJumpOffset(rowCount, model.line, SOURCE_DEFAULT_VIEW)
  const initialWindow = sourceRowWindow(rowCount, initialTop, SOURCE_DEFAULT_VIEW)
  const windowRef = useRef(initialWindow)
  const [rows, setRows] = useState<{ start: number; end: number }>(initialWindow)
  const updateWindow = (top: number, height: number): void => {
    const next = sourceRowWindow(rowCount, top, height)
    if (windowRef.current.start === next.start && windowRef.current.end === next.end) return
    windowRef.current = next
    setRows(next)
  }
  useEffect(() => {
    setExpandedLines(new Set())
    const element = scrollRef.current
    if (!element) return
    const top = sourceJumpOffset(rowCount, model.line, element.clientHeight)
    element.scrollTop = top
    updateWindow(element.scrollTop, element.clientHeight)
    const Resize = element.ownerDocument?.defaultView?.ResizeObserver
    const observer = Resize ? new Resize(() => updateWindow(element.scrollTop, element.clientHeight)) : null
    observer?.observe(element)
    return () => observer?.disconnect()
  }, [model, rowCount])
  const start = Math.min(rows.start, rowCount)
  const end = Math.min(rows.end, rowCount)
  const renderedRows: unknown[] = []
  for (let index = start; index < end; index += 1) {
    const lineNumber = index + 1
    const expanded = expandedLines.has(lineNumber)
    const cacheKey = expanded ? `${index}:full` : `${index}:soft`
    let cached = tokenCache.get(cacheKey)
    if (!cached) {
      const display = sourceLineText(model.text, lineStarts, index)
      if (!expanded && display.length > SOURCE_LINE_SOFT_LIMIT) {
        cached = {
          tokens: tokenizeSourceLine(display.slice(0, SOURCE_LINE_SOFT_LIMIT), model.lang),
          truncatedChars: display.length - SOURCE_LINE_SOFT_LIMIT,
        }
      } else {
        cached = { tokens: tokenizeSourceLine(display, model.lang), truncatedChars: 0 }
      }
      tokenCache.set(cacheKey, cached)
    }
    const marked = model.line === lineNumber
    renderedRows.push(
      h('div', { key: lineNumber, className: 'dsh-uml-source-line', 'data-source-line': lineNumber, 'data-marked': marked },
        h('span', { className: 'dsh-uml-source-gutter', 'aria-hidden': true }, String(lineNumber)),
        h('code', null,
          ...cached.tokens.map((token, n) => h('span', { key: n, 'data-token': token.kind }, token.text)),
          cached.truncatedChars > 0 ? h('button', {
            key: 'expand',
            type: 'button',
            className: 'dsh-uml-source-expand',
            onClick: () => {
              const next = new Set(expandedLines)
              next.add(lineNumber)
              setExpandedLines(next)
            },
          }, text.t('source.expandLine', { count: String(cached.truncatedChars) })) : null,
        )),
    )
  }
  return h('section', { className: 'dsh-uml-drawer dsh-uml-source', role: 'dialog',
    'aria-label': text.t('source.label', { title: model.title }) },
    h(DockResizer, { text }),
    h('header', { className: 'dsh-uml-window-header' },
      back ? h('button', { type: 'button', 'aria-label': text.t('source.back'), title: text.t('source.back'),
        onClick: () => controller.backToCard() }, '‹') : null,
      h('strong', null, model.title),
      h('button', { type: 'button', 'aria-label': text.t('source.close'), onClick: () => { void controller.closeDrawer() } }, '×')),
    h('div', { className: 'dsh-uml-source-scroll', ref: scrollRef, tabIndex: 0, 'data-source-rows': rowCount,
      onScroll: (event: { currentTarget: HTMLElement }) => {
        const element = event.currentTarget
        updateWindow(element.scrollTop, element.clientHeight)
      } },
    h('div', { key: 'before', 'aria-hidden': true, style: { height: start * SOURCE_ROW_HEIGHT } }),
    ...renderedRows,
    h('div', { key: 'after', 'aria-hidden': true, style: { height: (rowCount - end) * SOURCE_ROW_HEIGHT } })))
}

export function Overlays({ controller }: { controller: OverlayController }): unknown {
  const [state, setState] = useState<OverlaySnapshot>(controller.current)
  const root = useRef<HTMLElement | null>(null)
  const [theme, setTheme] = useState<Theme | null>(null)
  useEffect(() => {
    const update = () => setTheme(resolveTheme(root.current ?? document.body))
    update()
    const observer = new MutationObserver(update)
    observer.observe(document.body, { attributes: true, attributeFilter: ['class', 'style', 'data-theme', 'data-ds-dark-theme'] })
    return () => observer.disconnect()
  }, [])
  useEffect(() => {
    setState(controller.current)
    return controller.subscribe(() => setState(controller.current))
  }, [controller])
  const [, setLanguage] = useState(textOf(controller).language)
  useEffect(() => textOf(controller).subscribe(() => setLanguage(textOf(controller).language)), [controller])
  const activeTheme = theme ?? resolveTheme(document.body)
  return h('div', { className: 'dsh-uml-overlay-root', ref: root },
    state.drawer === 'source' && state.source
      ? h(SourceView, { key: 'source', model: state.source, controller, back: state.card !== null })
      : h(ClassCard, { key: 'card', state, controller, theme: activeTheme }),
    state.failure ? h('div', { role: 'status', className: 'dsh-uml-overlay-failure' }, state.failure) : null)
}
