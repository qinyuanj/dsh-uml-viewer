import { defaultProposalName, type BreadcrumbLevel, type DeclutterMode } from '@dsh-uml-viewer/contracts'
import type { PanelController, PanelStatus } from './panel.js'
import { ENGLISH_TEXT, type PanelText, type TextKey } from './locale.js'
import { mountMoreMenu, moreMenuEntries, type MoreMenuEntry } from './more-menu.js'
import { mountContextSwitcher, SWITCHER_STYLE, type SwitcherActions } from './context-switcher.js'

const DECLUTTER_LABELS: Readonly<Record<DeclutterMode, TextKey>> = {
  full: 'more.declutter.full',
  arrows: 'more.declutter.arrows',
  triangles: 'more.removeArrows',
  elements: 'more.declutter.elements',
  classes: 'more.declutter.classes',
}

function declutterName(mode: string, text: PanelText): string {
  const key = DECLUTTER_LABELS[mode as DeclutterMode] ?? 'more.declutter.full'
  return text.t(key)
}

export const TOPBAR_STYLE = `
.dsh-uml-viewer-topbar {
  position: relative;
  display: flex; flex-wrap: wrap; align-items: center; gap: 4px; flex: 0 0 auto; min-height: 36px; padding: 4px 8px;
  border-bottom: 1px solid var(--dsw-alias-border-l2);
  background: var(--dsw-alias-bg-layer-2); color: var(--dsw-alias-label-primary);
  font: 12px/1.4 var(--dsw-font-family, system-ui);
}
.dsh-uml-viewer-topbar button {
  appearance: none; border: 1px solid transparent; border-radius: 4px; padding: 3px 8px;
  background: transparent; color: var(--dsw-alias-label-secondary);
  font: inherit; cursor: pointer; white-space: nowrap; transition: background-color 120ms ease, color 120ms ease;
}
.dsh-uml-viewer-topbar button:hover { background: var(--dsw-alias-interactive-bg-hover); color: var(--dsw-alias-label-primary); }
.dsh-uml-viewer-topbar button:active { background: var(--dsw-alias-interactive-bg-active); }
.dsh-uml-viewer-topbar button:focus-visible,
.dsh-uml-viewer-topbar .dsh-uml-viewer-search input:focus-visible {
  outline: var(--dsw-focus-ring-width, 2px) solid var(--dsw-focus-ring-color, var(--dsw-alias-state-business-primary));
  outline-offset: 1px;
}
.dsh-uml-viewer-topbar button:disabled { opacity: 0.45; cursor: default; background: transparent; }
.dsh-uml-viewer-topbar button.dsh-uml-viewer-declutter[data-mode]:not([data-mode="full"]) {
  color: var(--dsw-alias-state-business-primary);
}
.dsh-uml-viewer-spacer { flex: 1 1 auto; }
.dsh-uml-viewer-crumbs { flex: 1 1 auto; min-width: 0; }
.dsh-uml-viewer-crumbs ol {
  display: flex; align-items: center; gap: 2px; min-width: 0; margin: 0; padding: 0; list-style: none;
}
.dsh-uml-viewer-crumbs li { display: flex; align-items: center; min-width: 0; }
.dsh-uml-viewer-crumbs li + li::before { content: '›'; padding: 0 1px; color: var(--dsw-alias-label-tertiary); }
.dsh-uml-viewer-crumbs button, .dsh-uml-viewer-crumbs [aria-current="page"] {
  max-width: 160px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
}
.dsh-uml-viewer-crumbs [aria-current="page"] { padding: 3px 4px; color: var(--dsw-alias-label-primary); }
.dsh-uml-viewer-search { position: relative; flex: 0 1 260px; min-width: 120px; }
.dsh-uml-viewer-search[hidden] { display: none; }
.dsh-uml-viewer-search input {
  box-sizing: border-box; width: 100%; border: 1px solid var(--dsw-alias-border-l2); border-radius: 4px;
  padding: 3px 8px; background: var(--dsw-alias-bg-base); color: var(--dsw-alias-label-primary); font: inherit;
}
.dsh-uml-viewer-results {
  position: absolute; z-index: 20; top: calc(100% + 4px); left: 0; right: 0; max-height: 320px; overflow: auto;
  margin: 0; padding: 4px; list-style: none; border: 1px solid var(--dsw-alias-border-l2); border-radius: 6px;
  background: var(--dsw-alias-bg-overlay); box-shadow: var(--dsw-shadow-lv2, 0 4px 16px rgb(0 0 0 / 20%));
}
.dsh-uml-viewer-results[hidden] { display: none; }
.dsh-uml-viewer-results li { margin: 0; padding: 0; }
.dsh-uml-viewer-results button {
  display: block; width: 100%; border: 0; border-radius: 3px; padding: 5px 8px; text-align: left;
  background: transparent; color: var(--dsw-alias-label-primary); font: inherit; cursor: pointer;
  overflow-wrap: anywhere;
}
.dsh-uml-viewer-results button[aria-selected="true"] { background: var(--dsw-alias-interactive-bg-active); }
.dsh-uml-viewer-results button:hover { background: var(--dsw-alias-interactive-bg-hover); }
.dsh-uml-viewer-empty { padding: 6px 8px; color: var(--dsw-alias-label-tertiary); }
${SWITCHER_STYLE}`

export interface TopBarOptions {
  controller: PanelController
  text?: PanelText
  onDone?: () => void
  moreEntries?: () => readonly MoreMenuEntry[]
  context?: SwitcherActions
}

export interface TopBar {
  readonly element: HTMLElement
  render(status: PanelStatus): void
  openSearch(): void
  focusSearch(): void
  owns(target: EventTarget | null): boolean
  dispose(): void
}

function labelButton(element: HTMLElement, label: string, title: string): void {
  element.textContent = label
  element.title = title
  element.setAttribute('aria-label', title)
}

export function mountTopBar(host: HTMLElement, options: TopBarOptions): TopBar {
  const text = options.text ?? ENGLISH_TEXT
  const controller = options.controller
  const doc = host.ownerDocument
  const bar = doc.createElement('div')
  bar.className = 'dsh-uml-viewer-topbar'
  const crumbs = doc.createElement('nav')
  crumbs.className = 'dsh-uml-viewer-crumbs'
  const spacer = doc.createElement('span')
  spacer.className = 'dsh-uml-viewer-spacer'
  let more: ReturnType<typeof mountMoreMenu> | null = null
  const switcher = mountContextSwitcher(doc, {
    text,
    actions: options.context ?? {
      choose: proposalId => { void controller.send({ action: 'context', proposalId }) },
      namespaceTree: () => { void controller.namespaceTree() },
      newProposal: () => { void controller.send({ action: 'new-proposal', name: defaultProposalName(new Date()) }) },
    },
    onOpen: () => {
      more?.close()
      if (controller.current.search.active) controller.closeSearch()
    },
    onDone: () => options.onDone?.(),
  })
  const declutterButton = doc.createElement('button')
  declutterButton.type = 'button'
  declutterButton.className = 'dsh-uml-viewer-declutter'
  const searchButton = doc.createElement('button')
  searchButton.type = 'button'
  searchButton.className = 'dsh-uml-viewer-search-open'
  searchButton.setAttribute('aria-controls', 'dsh-uml-viewer-search')
  const search = doc.createElement('div')
  search.className = 'dsh-uml-viewer-search'
  search.id = 'dsh-uml-viewer-search'
  search.hidden = true
  const input = doc.createElement('input')
  input.type = 'search'
  input.autocomplete = 'off'
  const results = doc.createElement('ul')
  results.className = 'dsh-uml-viewer-results'
  results.setAttribute('role', 'listbox')
  results.hidden = true
  search.append(input, results)
  const moreButton = doc.createElement('button')
  moreButton.type = 'button'
  moreButton.className = 'dsh-uml-viewer-more'
  bar.append(crumbs, spacer, switcher.element, declutterButton, searchButton, search, moreButton)
  host.appendChild(bar)

  more = mountMoreMenu(bar, moreButton, {
    text,
    entries: () => [...moreMenuEntries(controller, text), ...(options.moreEntries?.() ?? [])],
    onOpen: () => {
      switcher.close()
      if (controller.current.search.active) controller.closeSearch()
    },
    onDone: () => options.onDone?.(),
  })

  let lastCrumbs = ''
  let lastResults = ''
  let lastSelection = -1
  let resultButtons: HTMLButtonElement[] = []
  let lastLanguage: string = text.language
  const labels = (): void => {
    crumbs.setAttribute('aria-label', text.t('breadcrumbs.label'))
    labelButton(searchButton, text.t('search.button'), text.t('search.button.title'))
    labelButton(moreButton, text.t('more.button'), text.t('more.button.title'))
    input.placeholder = text.t('search.placeholder')
    input.setAttribute('aria-label', text.t('search.label'))
    results.setAttribute('aria-label', text.t('search.results'))
  }
  const renderCrumbs = (levels: readonly BreadcrumbLevel[]): void => {
    const signature = JSON.stringify(levels.map(level => [level.id, level.name]))
    if (signature === lastCrumbs) return
    lastCrumbs = signature
    const list = doc.createElement('ol')
    levels.forEach((level, index) => {
      const item = doc.createElement('li')
      if (index + 1 === levels.length) {
        const current = doc.createElement('span')
        current.setAttribute('aria-current', 'page')
        current.textContent = level.name
        item.appendChild(current)
      } else {
        const choice = doc.createElement('button')
        choice.type = 'button'
        choice.dataset.level = String(index)
        labelButton(choice, level.name, text.t('breadcrumb.go', { name: level.name }))
        choice.addEventListener('click', () => {
          void controller.backTo(level.id)
          options.onDone?.()
        })
        item.appendChild(choice)
      }
      list.appendChild(item)
    })
    crumbs.replaceChildren(list)
  }
  const renderSearch = (status: PanelStatus): void => {
    searchButton.setAttribute('aria-expanded', String(status.search.active))
    search.hidden = !status.search.active
    if (doc.activeElement !== input && input.value !== status.search.query) input.value = status.search.query
    const emptyState = status.search.active && status.search.query.trim() !== '' && status.search.results.length === 0
    const signature = JSON.stringify([status.search.active, emptyState, status.search.results])
    if (signature !== lastResults) {
      lastResults = signature
      lastSelection = -1
      resultButtons = []
      results.replaceChildren()
      results.hidden = !status.search.active
      if (emptyState) {
        const empty = doc.createElement('li')
        empty.className = 'dsh-uml-viewer-empty'
        empty.textContent = text.t('search.empty')
        results.appendChild(empty)
      }
      status.search.results.forEach((result, index) => {
        const row = doc.createElement('li')
        const choice = doc.createElement('button')
        choice.type = 'button'
        choice.setAttribute('role', 'option')
        choice.setAttribute('aria-selected', String(index === status.search.selection))
        choice.textContent = result.label
        choice.addEventListener('click', () => {
          controller.moveSearch(index - controller.current.search.selection)
          controller.activateSearch()
          controller.closeSearch()
          options.onDone?.()
        })
        resultButtons.push(choice)
        row.appendChild(choice)
        results.appendChild(row)
      })
    }
    if (status.search.selection !== lastSelection) {
      if (lastSelection >= 0 && lastSelection < resultButtons.length) {
        resultButtons[lastSelection]!.setAttribute('aria-selected', 'false')
      }
      lastSelection = status.search.selection
      if (lastSelection >= 0 && lastSelection < resultButtons.length) {
        const active = resultButtons[lastSelection]!
        active.setAttribute('aria-selected', 'true')
        active.scrollIntoView?.({ block: 'nearest' })
      }
    }
  }
  const renderDeclutter = (status: PanelStatus): void => {
    const mode = controller.declutterMode
    const modeLabel = declutterName(mode, text)
    const nextLabel = declutterName(controller.nextDeclutter(1), text)
    declutterButton.dataset.mode = mode
    declutterButton.disabled = status.frame === null
    labelButton(declutterButton, modeLabel, text.t('declutter.button.title', { mode: modeLabel, next: nextLabel }))
  }
  const render = (status: PanelStatus): void => {
    renderCrumbs(status.breadcrumbs)
    switcher.render({ context: status.context, proposals: status.proposals })
    renderDeclutter(status)
    renderSearch(status)
  }
  const focusSearch = (): void => {
    search.hidden = false
    searchButton.setAttribute('aria-expanded', 'true')
    input.focus()
  }
  const openSearch = (): void => {
    switcher.close()
    more?.close()
    controller.openSearch()
    focusSearch()
  }
  const onDeclutterClick = (event: MouseEvent): void => {
    switcher.close()
    more?.close()
    void controller.cycleDeclutter(event.shiftKey ? -1 : 1).catch(() => {})
    options.onDone?.()
  }
  const onSearchButton = (): void => {
    if (controller.current.search.active) {
      controller.closeSearch()
      options.onDone?.()
    } else {
      openSearch()
    }
  }
  const onSearchKey = (event: KeyboardEvent): void => {
    if (event.isComposing || event.keyCode === 229) return
    if (!['ArrowDown', 'ArrowUp', 'Enter', 'Escape'].includes(event.key)
      && !((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'f')) return
    event.preventDefault()
    event.stopPropagation()
    controller.key(event.key, { control: event.ctrlKey || event.metaKey })
    if (event.key === 'Escape') input.blur()
  }
  const onSearchInput = (): void => controller.setSearchQuery(input.value)
  declutterButton.addEventListener('click', onDeclutterClick)
  searchButton.addEventListener('click', onSearchButton)
  input.addEventListener('keydown', onSearchKey)
  input.addEventListener('input', onSearchInput)
  labels()
  renderDeclutter(controller.current)
  const unsubscribe = text.subscribe(() => {
    if (text.language === lastLanguage) return
    lastLanguage = text.language
    labels()
    lastCrumbs = ''
    lastResults = ''
    const current = controller.current
    renderCrumbs(current.breadcrumbs)
    switcher.render({ context: current.context, proposals: current.proposals })
    renderDeclutter(current)
    renderSearch(current)
  })
  return {
    element: bar,
    render,
    openSearch,
    focusSearch,
    owns: target => target === input
      || (target !== null && (search.contains?.(target as Node) === true || switcher.element.contains?.(target as Node) === true)),
    dispose() {
      unsubscribe()
      declutterButton.removeEventListener('click', onDeclutterClick)
      searchButton.removeEventListener('click', onSearchButton)
      input.removeEventListener('keydown', onSearchKey)
      input.removeEventListener('input', onSearchInput)
      more?.dispose()
      switcher.dispose()
      bar.remove()
    },
  }
}
