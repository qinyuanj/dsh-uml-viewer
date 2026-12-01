import type { PanelController } from './panel.js'
import { ENGLISH_TEXT, type PanelText } from './locale.js'
import { bindMenuNav, bindOutsideClick, el } from './popover.js'

export interface MoreMenuEntry {
  readonly id: string; label(): string; readonly shortcut?: string; readonly role?: 'menuitemradio'
  readonly group?: 'declutter'; checked?(): boolean; disabled?(): boolean; run(): void
}

export const MORE_MENU_STYLE = `
.dsh-uml-viewer-more-menu { position: absolute; z-index: 60; min-width: 180px; max-width: calc(100% - 16px); padding: 4px; border: 1px solid var(--dsw-alias-border-l2); border-radius: 6px; background: var(--dsw-alias-bg-overlay); color: var(--dsw-alias-label-primary); box-shadow: var(--dsw-shadow-lv2, 0 4px 16px rgb(0 0 0 / 20%)); font: 12px/1.4 var(--dsw-font-family, system-ui); }
.dsh-uml-viewer-more-menu[hidden] { display: none; }
.dsh-uml-viewer-more-menu button { display: flex; align-items: center; gap: 12px; width: 100%; border: 0; border-radius: 3px; padding: 6px 10px; text-align: left; background: transparent; color: inherit; font: inherit; cursor: pointer; }
.dsh-uml-viewer-more-menu button:hover, .dsh-uml-viewer-more-menu button:focus-visible { background: var(--dsw-alias-interactive-bg-hover); outline: 1px solid var(--dsw-focus-ring-color, var(--dsw-alias-state-business-primary)); }
.dsh-uml-viewer-more-menu button:disabled { opacity: .45; cursor: default; background: transparent; }
.dsh-uml-viewer-more-menu .dsh-uml-viewer-more-check { flex: 0 0 auto; width: 1em; text-align: center; }
.dsh-uml-viewer-more-menu .dsh-uml-viewer-more-text { flex: 1 1 auto; }
.dsh-uml-viewer-more-menu .dsh-uml-viewer-more-shortcut { flex: 0 0 auto; color: var(--dsw-alias-label-tertiary); }
`

export function moreMenuEntries(controller: PanelController, text: PanelText): MoreMenuEntry[] {
  return [{ id: 'fit', label: () => text.t('more.fit'), shortcut: 'Ctrl+0', disabled: () => controller.current.frame === null, run: () => controller.fit() }]
}

export interface MoreMenuOptions { text?: PanelText; entries: () => readonly MoreMenuEntry[]; onOpen?: () => void; onDone?: () => void }
export interface MoreMenu { toggle(): void; open(): void; close(): void; isOpen(): boolean; dispose(): void }

let counter = 0
const MENU_GAP = 4, MENU_EDGE = 4

export function mountMoreMenu(host: HTMLElement, trigger: HTMLButtonElement, options: MoreMenuOptions): MoreMenu {
  const text = options.text ?? ENGLISH_TEXT
  const doc = host.ownerDocument
  const menuId = `dsh-uml-viewer-more-${++counter}`
  const menu = el(doc, 'div', 'dsh-uml-viewer-more-menu')
  menu.id = menuId
  menu.hidden = true
  let items: HTMLButtonElement[] = []
  let open = false
  let unDocOutside: (() => void) | null = null
  trigger.setAttribute('aria-haspopup', 'menu')
  trigger.setAttribute('aria-expanded', 'false')

  const bounds = (node: Element | null): DOMRect | null =>
    node !== null && typeof (node as HTMLElement).getBoundingClientRect === 'function' ? (node as HTMLElement).getBoundingClientRect() : null

  const place = (): void => {
    const anchor = bounds(trigger), bar = bounds(host)
    if (!anchor || !bar) return
    const width = menu.offsetWidth ?? 0, height = menu.offsetHeight ?? 0
    const below = anchor.bottom - bar.top + MENU_GAP
    const panel = bounds(host.parentElement)
    const room = panel ? panel.bottom - bar.top - below : Number.POSITIVE_INFINITY
    menu.style.top = `${height > room ? Math.max(0, anchor.top - bar.top - MENU_GAP - height) : below}px`
    menu.style.left = `${Math.max(MENU_EDGE, Math.min(anchor.right - bar.left - width, bar.width - width - MENU_EDGE))}px`
  }

  const watchResize = (listen: boolean): void => {
    const view = doc.defaultView as unknown as { addEventListener?: (t: string, h: () => void) => void; removeEventListener?: (t: string, h: () => void) => void } | null
    if (listen) view?.addEventListener?.('resize', place)
    else view?.removeEventListener?.('resize', place)
  }

  const close = (): void => {
    watchResize(false)
    if (!open) return
    open = false
    unDocOutside?.()
    unDocOutside = null
    menu.hidden = true
    menu.removeAttribute('role')
    trigger.setAttribute('aria-expanded', 'false')
    trigger.removeAttribute('aria-controls')
  }

  const build = (): void => {
    menu.setAttribute('aria-label', text.t('more.label'))
    menu.replaceChildren()
    const entries = options.entries()
    const hasChecks = entries.some(e => e.checked !== undefined)
    let currentGroup: MoreMenuEntry['group']
    let container = menu
    items = entries.map(entry => {
      if (entry.group !== currentGroup) {
        currentGroup = entry.group
        container = entry.group ? el(doc, 'div') : menu
        if (entry.group) { container.setAttribute('role', 'group'); container.setAttribute('aria-label', text.t('more.declutter.label')); menu.appendChild(container) }
      }
      const button = el(doc, 'button')
      button.type = 'button'
      button.dataset.entry = entry.id
      const checked = entry.checked?.() ?? false
      button.setAttribute('role', entry.role ?? (entry.checked ? 'menuitemcheckbox' : 'menuitem'))
      if (entry.checked) button.setAttribute('aria-checked', String(checked))
      button.disabled = entry.disabled?.() ?? false
      const label = el(doc, 'span', 'dsh-uml-viewer-more-text', entry.label())
      const shortcut = el(doc, 'span', 'dsh-uml-viewer-more-shortcut', entry.shortcut ?? '')
      shortcut.setAttribute('aria-hidden', 'true')
      if (hasChecks) {
        const check = el(doc, 'span', 'dsh-uml-viewer-more-check', checked ? '✓' : '')
        check.setAttribute('aria-hidden', 'true')
        button.append(check, label, shortcut)
      } else { button.append(label, shortcut) }
      if (entry.shortcut) button.setAttribute('aria-keyshortcuts', entry.shortcut)
      button.addEventListener('click', () => { close(); entry.run(); options.onDone?.() })
      container.appendChild(button)
      return button
    })
  }

  const show = (): void => {
    if (open) { close(); return }
    options.onOpen?.()
    build()
    open = true
    menu.hidden = false
    place()
    watchResize(true)
    unDocOutside = bindOutsideClick(doc, () => open, close, () => [trigger, menu], true)
    menu.setAttribute('role', 'menu')
    trigger.setAttribute('aria-expanded', 'true')
    trigger.setAttribute('aria-controls', menuId)
    items[0]?.focus()
  }

  trigger.addEventListener('click', show)
  const unHostOutside = bindOutsideClick(host, () => open, close, () => [trigger, menu])
  const unNav = bindMenuNav(host, doc, () => open, () => items, close, () => trigger)
  host.appendChild(menu)
  return {
    toggle: show,
    open: () => { if (!open) show() },
    close,
    isOpen: () => open,
    dispose() { close(); trigger.removeEventListener('click', show); unHostOutside(); unNav(); menu.remove() },
  }
}
