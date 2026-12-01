import type { DiscussionContext, ProposalEntry } from '@dsh-uml-viewer/contracts'
import { ENGLISH_TEXT, type PanelText } from './locale.js'
import { bindMenuNav, bindOutsideClick, el } from './popover.js'

export const SWITCHER_STYLE = `
.dsh-uml-viewer-switcher { position: relative; flex: 0 1 auto; min-width: 0; max-width: 40%; display: flex; }
.dsh-uml-viewer-topbar .dsh-uml-viewer-switcher-button { display: flex; align-items: center; gap: 4px; min-width: 0; max-width: 100%; color: var(--dsw-alias-label-primary); }
.dsh-uml-viewer-switcher-name { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.dsh-uml-viewer-switcher-caret { flex: 0 0 auto; color: var(--dsw-alias-label-tertiary); }
.dsh-uml-viewer-switcher-menu { position: absolute; z-index: 60; top: calc(100% + 4px); left: 0; min-width: 200px; max-width: min(360px, 90vw); max-height: 320px; overflow: auto; padding: 4px; border: 1px solid var(--dsw-alias-border-l2); border-radius: 6px; background: var(--dsw-alias-bg-overlay); color: var(--dsw-alias-label-primary); box-shadow: var(--dsw-shadow-lv2, 0 4px 16px rgb(0 0 0 / 20%)); font: 12px/1.4 var(--dsw-font-family, system-ui); }
.dsh-uml-viewer-switcher-menu[hidden] { display: none; }
.dsh-uml-viewer-topbar .dsh-uml-viewer-switcher-menu button { display: flex; align-items: center; gap: 8px; width: 100%; border: 0; border-radius: 3px; padding: 6px 10px; text-align: left; background: transparent; color: inherit; font: inherit; cursor: pointer; white-space: normal; overflow-wrap: anywhere; }
.dsh-uml-viewer-topbar .dsh-uml-viewer-switcher-menu button:hover, .dsh-uml-viewer-topbar .dsh-uml-viewer-switcher-menu button:focus-visible { background: var(--dsw-alias-interactive-bg-hover); outline: 1px solid var(--dsw-focus-ring-color, var(--dsw-alias-state-business-primary)); }
.dsh-uml-viewer-switcher-check { flex: 0 0 auto; width: 1em; text-align: center; }
.dsh-uml-viewer-switcher-heading { padding: 6px 10px 2px; color: var(--dsw-alias-label-tertiary); }
.dsh-uml-viewer-switcher-separator { height: 1px; margin: 4px 0; background: var(--dsw-alias-border-l2); }
`

export interface SwitcherActions { choose(proposalId: string | null): void; namespaceTree(): void; newProposal(): void }
export interface SwitcherView { context: DiscussionContext | null; proposals: readonly ProposalEntry[] }
export interface ContextSwitcherOptions { text?: PanelText; actions: SwitcherActions; onOpen?: () => void; onDone?: () => void }
export interface ContextSwitcher { readonly element: HTMLElement; render(view: SwitcherView): void; isOpen(): boolean; close(): void; dispose(): void }

const discussed = (context: DiscussionContext | null): string | null =>
  context?.kind === 'proposal' ? context.proposalId ?? null : null

export function returnToSourceTree(context: DiscussionContext | null, actions: SwitcherActions): void {
  if (context?.kind === 'proposal') actions.choose(null)
  else actions.namespaceTree()
}

function contextName(view: SwitcherView, text: PanelText): string {
  const id = discussed(view.context)
  if (view.context?.kind !== 'proposal') return text.t('switcher.source')
  return view.context.name ?? view.proposals.find(entry => entry.id === id)?.name ?? id ?? text.t('summary.proposal')
}

let counter = 0

export function mountContextSwitcher(doc: Document, options: ContextSwitcherOptions): ContextSwitcher {
  const text = options.text ?? ENGLISH_TEXT
  const root = el(doc, 'div', 'dsh-uml-viewer-switcher')
  const trigger = el(doc, 'button', 'dsh-uml-viewer-switcher-button')
  trigger.type = 'button'
  trigger.setAttribute('aria-haspopup', 'menu')
  trigger.setAttribute('aria-expanded', 'false')
  const name = el(doc, 'span', 'dsh-uml-viewer-switcher-name')
  const caret = el(doc, 'span', 'dsh-uml-viewer-switcher-caret', '▾')
  caret.setAttribute('aria-hidden', 'true')
  trigger.append(name, caret)
  const menuId = `dsh-uml-viewer-switcher-${++counter}`
  const menu = el(doc, 'div', 'dsh-uml-viewer-switcher-menu')
  menu.id = menuId
  menu.hidden = true
  root.append(trigger, menu)

  let view: SwitcherView = { context: null, proposals: [] }
  let items: HTMLButtonElement[] = []
  let open = false
  let unOutside: (() => void) | null = null

  const label = (): void => {
    const current = contextName(view, text)
    name.textContent = current
    trigger.title = text.t('switcher.title', { name: current })
    trigger.setAttribute('aria-label', text.t('context.label', { name: current }))
    trigger.dataset.kind = view.context?.kind ?? 'real'
    menu.setAttribute('aria-label', text.t('switcher.label'))
  }

  const close = (): void => {
    if (!open) return
    open = false
    unOutside?.()
    unOutside = null
    menu.hidden = true
    menu.removeAttribute('role')
    trigger.setAttribute('aria-expanded', 'false')
    trigger.removeAttribute('aria-controls')
  }

  const item = (caption: string, role: string, act: () => void, checked?: boolean): HTMLButtonElement => {
    const button = el(doc, 'button')
    button.type = 'button'
    button.setAttribute('role', role)
    const check = el(doc, 'span', 'dsh-uml-viewer-switcher-check', checked ? '✓' : '')
    check.setAttribute('aria-hidden', 'true')
    if (checked !== undefined) button.setAttribute('aria-checked', String(checked))
    button.append(check, el(doc, 'span', undefined, caption))
    button.addEventListener('click', () => { close(); act(); options.onDone?.() })
    return button
  }

  const build = (): void => {
    const active = discussed(view.context)
    const source = item(text.t('switcher.source'), 'menuitemradio', () => returnToSourceTree(view.context, options.actions), active === null)
    source.dataset.entry = 'source'
    const rows: HTMLElement[] = [source]
    items = [source]
    if (view.proposals.length > 0) {
      const heading = el(doc, 'div', 'dsh-uml-viewer-switcher-heading', text.t('switcher.proposals'))
      heading.setAttribute('role', 'presentation')
      rows.push(heading)
      for (const proposal of view.proposals) {
        const choice = item(proposal.name, 'menuitemradio', () => {
          if (proposal.id !== discussed(view.context)) options.actions.choose(proposal.id)
        }, proposal.id === active)
        choice.dataset.entry = 'proposal'
        choice.dataset.proposalId = proposal.id
        rows.push(choice)
        items.push(choice)
      }
    }
    const separator = el(doc, 'div', 'dsh-uml-viewer-switcher-separator')
    separator.setAttribute('role', 'separator')
    const create = item(text.t('switcher.newProposal'), 'menuitem', () => options.actions.newProposal())
    create.dataset.entry = 'new-proposal'
    items.push(create)
    rows.push(separator, create)
    menu.replaceChildren(...rows)
  }

  const show = (): void => {
    if (open) { close(); return }
    options.onOpen?.()
    build()
    open = true
    menu.hidden = false
    menu.setAttribute('role', 'menu')
    trigger.setAttribute('aria-expanded', 'true')
    trigger.setAttribute('aria-controls', menuId)
    unOutside = bindOutsideClick(doc, () => open, close, () => [root], true)
    ;(items.find(e => e.getAttribute('aria-checked') === 'true') ?? items[0])?.focus()
  }

  const triggerKey = (e: KeyboardEvent): void => {
    if (open || e.isComposing || e.key !== 'ArrowDown') return
    e.preventDefault(); e.stopPropagation(); show()
  }
  trigger.addEventListener('click', show)
  trigger.addEventListener('keydown', triggerKey)
  const unNav = bindMenuNav(root, doc, () => open, () => items, close, () => trigger, true)
  label()
  return {
    element: root,
    render(next) {
      const changed = discussed(next.context) !== discussed(view.context) || JSON.stringify(next.proposals) !== JSON.stringify(view.proposals)
      view = next
      label()
      if (open && changed) {
        const focused = (doc.activeElement as HTMLElement | null)?.dataset?.proposalId ?? (doc.activeElement as HTMLElement | null)?.dataset?.entry
        build()
        ;(items.find(e => e.dataset.proposalId === focused || e.dataset.entry === focused) ?? items[0])?.focus()
      }
    },
    isOpen: () => open,
    close,
    dispose() { close(); trigger.removeEventListener('click', show); trigger.removeEventListener('keydown', triggerKey); unNav(); root.remove() },
  }
}
