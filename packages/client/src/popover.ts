export function el<K extends keyof HTMLElementTagNameMap>(
  doc: Document, tag: K, className?: string, text?: string,
): HTMLElementTagNameMap[K] {
  const node = doc.createElement(tag)
  if (className) node.className = className
  if (text !== undefined) node.textContent = text
  return node
}

export function isInside(target: EventTarget | null, ...roots: (Element | null | undefined)[]): boolean {
  let current = target as (Node & { parent?: Node | null }) | null
  for (const root of roots) {
    if (!root || !current) continue
    if (current === root || (typeof root.contains === 'function' && root.contains(current))) return true
  }
  while (current !== null) {
    for (const root of roots) if (root && current === root) return true
    current = (current.parentNode ?? current.parent ?? null) as (Node & { parent?: Node | null }) | null
  }
  return false
}

export function bindOutsideClick(
  host: EventTarget,
  isOpen: () => boolean,
  close: () => void,
  inside: () => (Element | null | undefined)[],
  capture = false,
): () => void {
  const onPointer = (event: Event): void => {
    if (!isOpen() || isInside(event.target, ...inside())) return
    close()
  }
  host.addEventListener?.('pointerdown', onPointer, capture)
  return () => host.removeEventListener?.('pointerdown', onPointer, capture)
}

export function bindEscape(
  host: EventTarget,
  isOpen: () => boolean,
  close: () => void,
  focusBack?: () => HTMLElement | null | undefined,
  capture = false,
): () => void {
  const onKey = (event: Event): void => {
    const e = event as KeyboardEvent
    if (!isOpen() || e.isComposing || e.key !== 'Escape') return
    e.preventDefault()
    e.stopPropagation()
    close()
    focusBack?.()?.focus?.()
  }
  host.addEventListener?.('keydown', onKey, capture)
  return () => host.removeEventListener?.('keydown', onKey, capture)
}

export function bindMenuNav(
  host: EventTarget,
  doc: Document,
  isOpen: () => boolean,
  getItems: () => HTMLButtonElement[],
  close: () => void,
  focusBack: () => HTMLElement | null | undefined,
  homeEnd = false,
): () => void {
  const onKey = (event: Event): void => {
    const e = event as KeyboardEvent
    if (!isOpen() || e.isComposing) return
    if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); close(); focusBack()?.focus?.(); return }
    if (e.key === 'Tab') { close(); return }
    const keys = homeEnd ? ['ArrowDown', 'ArrowUp', 'Home', 'End'] : ['ArrowDown', 'ArrowUp']
    if (!keys.includes(e.key)) return
    e.preventDefault()
    if (homeEnd) e.stopPropagation()
    const list = getItems().filter(item => !item.disabled)
    if (list.length === 0) return
    const index = list.indexOf(doc.activeElement as HTMLButtonElement)
    const next = e.key === 'Home' ? 0 : e.key === 'End' ? list.length - 1
      : index < 0 ? 0 : (index + (e.key === 'ArrowDown' ? 1 : -1) + list.length) % list.length
    list[next]?.focus()
  }
  host.addEventListener?.('keydown', onKey, true)
  return () => host.removeEventListener?.('keydown', onKey, true)
}
