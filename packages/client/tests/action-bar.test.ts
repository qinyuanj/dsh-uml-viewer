import { describe, expect, it } from 'vitest'
import type { PanelAck, PanelAction } from '@dsh-uml-viewer/contracts'
import { elementSelection, mountActionBar, type ElementSelection } from '../src/action-bar.js'
import { Element, makeDocument } from './dom.js'
import { golden, withSyntheticProposalAndIndicator } from './frames.js'

const root = golden('root')
const core = golden('core-selected')
const withProposal = withSyntheticProposalAndIndicator(root)
const settle = () => new Promise(resolve => setImmediate(resolve))

describe('selection action bar', () => {
  it('classifies classes, drillable components, foreign ovals, member rows, proposal packages, and ports', () => {
    expect(elementSelection(null, root)).toBeNull()
    expect(elementSelection('{:kind :class :id :core.order :drill? false}', core)).toEqual({ kind: 'class', id: ':core.order', name: 'Order' })
    expect(elementSelection('{:drill? true, :id :core, :kind :class}', root)).toEqual({ kind: 'component', id: ':core', name: 'Core' })
    expect(elementSelection('{:kind :class :id :serde :drill? false}', root)).toEqual({ kind: 'foreign', id: ':serde', name: 'serde' })
    expect(elementSelection('{:kind :child :id :core.order.price :parent :core.order}', core))
      .toEqual({ kind: 'class', id: ':core.order.price', name: 'price', member: true })
    expect(elementSelection('{:kind :package :id :proposal.domain}', withProposal))
      .toEqual({ kind: 'component', id: ':proposal.domain', name: 'Domain' })
    expect(elementSelection('{:kind :package :id :view}', root)).toBeNull()
    expect(elementSelection('{:kind :port :id :api}', core)).toBeNull()
  })

  it('renders actions per selection kind, manages secondary menu role, and reports refusals', async () => {
    const doc = makeDocument()
    const host = new Element('div', doc)
    const actions: PanelAction[] = [], cards: string[] = [], reports: (string | null)[] = []
    let ack: PanelAck = { accepted: true, reason: null }
    const bar = mountActionBar(host as unknown as HTMLElement, {
      send: async a => { actions.push(a); return ack },
      openCard: id => { cards.push(id) },
      report: r => reports.push(typeof r === 'function' ? r() : r),
    })
    const el = bar.element as unknown as Element
    const hiddenWithin = (child: Element): boolean => {
      for (let n: Element | null = child; n && n !== el; n = n.parent) if (n.hidden) return true
      return el.hidden
    }
    const buttons = () => el.descendants().filter(c => c.tagName === 'button' && !hiddenWithin(c))
    const named = (label: string) => buttons().find(b => b.textContent === label || b.getAttribute('aria-label') === label)!
    const labels = () => buttons().map(b => b.textContent || b.getAttribute('aria-label'))
    const menu = () => el.descendants().find(c => c.className.includes('dsh-uml-viewer-action-menu'))!

    expect(el.hidden).toBe(true)
    bar.render({ kind: 'class', id: ':core.order', name: 'Order' } as ElementSelection)
    expect(labels()).toEqual(['Open class card', 'Refresh CRAP', 'Differential mutation', 'Hide', 'More requests'])
    named('Open class card').fire('click')
    expect(cards).toEqual([':core.order'])

    expect(menu().hasAttribute('role')).toBe(false)
    named('More requests').fire('click')
    expect(menu().getAttribute('role')).toBe('menu')
    named('Full mutation (--mutate-all)').fire('click')
    await settle()
    expect(actions.at(-1)).toEqual({ action: 'quality-request', request: 'refresh-mutate-all', id: ':core.order' })
    expect(menu().hasAttribute('role')).toBe(false)

    named('More requests').fire('click')
    el.fire('keydown', { key: 'Escape', isComposing: false })
    expect(menu().hasAttribute('role')).toBe(false)

    bar.render({ kind: 'class', id: ':core.order.price', name: 'price', member: true })
    expect(labels()).toEqual(['Refresh CRAP', 'Differential mutation', 'Hide', 'More requests'])

    bar.render({ kind: 'component', id: ':core', name: 'Core' })
    named('Drill in').fire('click')
    await settle()
    expect(actions.at(-1)).toEqual({ action: 'drill-in', id: ':core' })

    bar.render({ kind: 'foreign', id: ':serde', name: 'serde' })
    expect(labels()).toEqual([])

    bar.render({ kind: 'class', id: ':core.order', name: 'Order' })
    ack = { accepted: false, reason: null }
    named('Refresh CRAP').fire('click')
    await settle()
    expect(reports.at(-1)).toBe('The request was not accepted.')
    bar.dispose()
  })
})
