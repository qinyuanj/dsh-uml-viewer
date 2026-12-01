import type { DrySummary, SceneFrame } from '@dsh-uml-viewer/contracts'
import { ENGLISH_TEXT, type PanelText } from './locale.js'
import type { MoreMenuEntry } from './more-menu.js'
import { bindEscape, el } from './popover.js'

export const DRY_CLUSTER_STYLE = `
.dsh-uml-dry { box-sizing: border-box; flex-direction: column; min-height: 0; overflow: auto; overscroll-behavior: contain; color: var(--dsw-alias-label-primary); font: 12px/1.5 var(--dsw-font-family, system-ui); }
.dsh-uml-dry[hidden] { display: none; }
.dsh-uml-dry[data-open=true] { display: flex; pointer-events: auto; position: absolute; z-index: 45; top: 8px; left: 8px; right: 8px; max-height: calc(100% - 16px); padding: 8px 12px 12px; border: 1px solid var(--dsw-alias-border-l2); border-radius: 6px; background: var(--dsw-alias-bg-overlay); box-shadow: var(--dsw-shadow-lv2, 0 4px 16px rgb(0 0 0 / 20%)); }
.dsh-uml-dry-header { flex: 0 0 auto; display: flex; align-items: center; gap: 8px; margin-bottom: 4px; }
.dsh-uml-dry-title { flex: 1 1 auto; margin: 0; font: inherit; font-weight: 600; }
.dsh-uml-dry-close { flex: 0 0 auto; appearance: none; border: 1px solid transparent; border-radius: 4px; padding: 0 6px; background: transparent; color: var(--dsw-alias-label-secondary); font: inherit; cursor: pointer; }
.dsh-uml-dry-close:hover { background: var(--dsw-alias-interactive-bg-hover); color: var(--dsw-alias-label-primary); }
.dsh-uml-dry-close:focus-visible { outline: var(--dsw-focus-ring-width, 2px) solid var(--dsw-focus-ring-color, var(--dsw-alias-state-business-primary)); outline-offset: 1px; }
.dsh-uml-dry-body { flex: 1 1 auto; min-height: 0; }
.dsh-uml-dry-state { margin: 2px 0; color: var(--dsw-alias-label-secondary); }
.dsh-uml-dry-list { margin: 2px 0; padding: 0; list-style: none; }
.dsh-uml-dry-cluster { margin: 0 0 6px; padding: 4px 6px; border-left: 2px solid var(--dsw-alias-state-business-primary); }
.dsh-uml-dry-cluster-label { margin: 0; font-weight: 600; }
.dsh-uml-dry-cluster button { display: block; max-width: 100%; border: 0; padding: 1px 0; background: transparent; color: var(--dsw-alias-label-secondary); font: inherit; text-align: left; overflow-wrap: anywhere; cursor: pointer; }
.dsh-uml-dry-cluster button:hover { color: var(--dsw-alias-label-primary); text-decoration: underline; }
`

export interface DryClusterOptions { text?: PanelText; locate?(id: string): void; onOpen?(): void; onDone?(): void }
export interface DryClusters {
  element: HTMLElement; render(frame: SceneFrame | null): void; show(): void; close(): void; isOpen(): boolean; dispose(): void
}

const stateLine = (dry: DrySummary | null, text: PanelText): string =>
  dry === null ? text.t('dry.unmeasured')
    : dry.clusterList.length === 0 ? text.t('dry.none')
      : text.t('dry.clusters', { count: String(dry.clusterList.length) })

export function mountDryClusters(host: HTMLElement, options: DryClusterOptions = {}): DryClusters {
  const text = options.text ?? ENGLISH_TEXT
  const doc = host.ownerDocument
  const element = el(doc, 'section', 'dsh-uml-dry')
  element.hidden = true
  element.setAttribute('role', 'dialog')
  const title = el(doc, 'h2', 'dsh-uml-dry-title')
  const closeButton = el(doc, 'button', 'dsh-uml-dry-close', '×')
  closeButton.type = 'button'
  const header = el(doc, 'div', 'dsh-uml-dry-header')
  header.append(title, closeButton)
  const body = el(doc, 'div', 'dsh-uml-dry-body')
  element.append(header, body)
  host.appendChild(element)

  let frame: SceneFrame | null = null
  let open = false
  let signature = ''

  const label = (): void => {
    title.textContent = text.t('dry.title')
    closeButton.setAttribute('aria-label', text.t('dry.close'))
    closeButton.title = text.t('dry.close')
  }
  const apply = (): void => { element.dataset.open = String(open); element.hidden = !open }
  const close = (): void => { if (!open) return; open = false; apply(); options.onDone?.() }

  const paint = (): void => {
    body.replaceChildren()
    const dry = frame?.dry ?? null
    body.appendChild(el(doc, 'p', 'dsh-uml-dry-state', stateLine(dry, text)))
    if (dry) body.appendChild(el(doc, 'p', 'dsh-uml-dry-state', text.t('dry.unattributed', { count: String(dry.unattributed) })))
    if (!dry || dry.clusterList.length === 0) return
    const list = el(doc, 'ul', 'dsh-uml-dry-list')
    for (const cluster of dry.clusterList) {
      const item = el(doc, 'li', 'dsh-uml-dry-cluster')
      item.appendChild(el(doc, 'p', 'dsh-uml-dry-cluster-label', text.t('dry.weakest', { value: cluster.weakest.toFixed(2) })))
      for (const member of cluster.members) {
        const parts = [member.file, ...(member.name ? [member.name] : []), `${member.startLine}-${member.endLine}`]
        const button = el(doc, 'button', undefined, text.t('dry.members', { value: parts.join(' ') }))
        button.type = 'button'
        if (member.class !== null) {
          const owner = member.class
          button.title = text.t('dry.class', { value: owner })
          button.setAttribute('aria-label', button.title)
          button.addEventListener('click', () => { open = false; apply(); options.locate?.(owner); options.onDone?.() })
        } else {
          button.disabled = true
          button.title = text.t('dry.unattributed.member')
          button.setAttribute('aria-label', button.title)
        }
        item.appendChild(button)
      }
      list.appendChild(item)
    }
    body.appendChild(list)
    if (dry.truncated) {
      body.appendChild(el(doc, 'p', 'dsh-uml-dry-state', text.t('dry.truncated', { shown: String(dry.shownClusters), total: String(dry.clusters) })))
    }
  }

  closeButton.addEventListener('click', close)
  const unEscape = bindEscape(element, () => open, close)
  label(); paint(); apply()
  const stopText = text.subscribe(() => { label(); paint() })

  return {
    element,
    render(next) {
      const nextSig = JSON.stringify(next?.dry ?? null)
      frame = next
      if (nextSig !== signature) paint()
      signature = nextSig
      apply()
    },
    show() { if (open) return; open = true; apply(); options.onOpen?.(); closeButton.focus?.() },
    close,
    isOpen: () => open,
    dispose() { stopText(); closeButton.removeEventListener('click', close); unEscape(); element.remove() },
  }
}

export function dryClusterEntries(list: DryClusters, text: PanelText): MoreMenuEntry[] {
  return [{ id: 'dry-clusters', label: () => text.t('dry.title'), run: () => list.show() }]
}
