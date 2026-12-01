import { expect, it } from 'vitest'
import { registerCleanup, setupHost, until } from './harness.js'

registerCleanup()

const card = {
  id: ':core.order', title: 'order', contentHeight: 342, viewHeight: 120, scroll: 192, maxScroll: 222,
  items: [{
    kind: 'name', y: 0, h: 20, text: 'order', color: { role: 'ink' }, titleFont: true, x: 16,
    clipRight: null, cells: [], bars: [], stripe: false, swatch: null, clickable: false, module: false, opName: null, rel: null,
  }],
}
const source = {
  file: 'D:/project/src/order.rs', title: 'src/order.rs:2', line: 2, lang: 'rust',
  rows: [
    { number: 1, text: '// order', display: '// order', marked: false, tokens: [{ text: '// order', kind: 'comment' }] },
    { number: 2, text: '\tpub fn place()', display: '  pub fn place()', marked: true,
      tokens: [{ text: '  ', kind: 'ink' }, { text: 'pub', kind: 'keyword' }, { text: ' fn place()', kind: 'ink' }] },
  ],
}

it('returns card and open-source on action acks, forwards overlay actions, and keeps overlays private to the caller', async () => {
  const s = await setupHost({ sessions: ['session-a'], resident: { card, source } })
  const first = await s.open('session-a')
  const second = await s.open('session-a')

  expect(await s.act('session-a', { action: 'card', viewHeight: 120 })).toEqual({ accepted: true, reason: null, card })
  expect(await s.act('session-a', { action: 'open-source', id: ':core.order', member: 'place' })).toEqual({ accepted: true, reason: null, source })
  await s.act('session-a', { action: 'open-card', at: [12, 34] })
  await s.act('session-a', { action: 'scroll-card', delta: 4, viewHeight: 120 })
  await s.act('session-a', { action: 'close-card' })
  await s.act('session-a', { action: 'search', query: 'sentinel' })

  await until(() => first.events.some(e => e.kind === 'search') && second.events.some(e => e.kind === 'search'))
  for (const watching of [first, second]) {
    expect(watching.events.map(e => e.kind)).not.toContain('card')
    expect(watching.events.map(e => e.kind)).not.toContain('source')
  }
  const sent = (await s.actionsLog('session-a')).map(e => e.action)
  expect(sent).toEqual(expect.arrayContaining(['open-card', 'scroll-card', 'close-card']))
})

it('handles null card and resident refusals without inventing models', async () => {
  const empty = await setupHost({ sessions: ['session-a'], resident: { card: null } })
  expect(await empty.act('session-a', { action: 'card', viewHeight: 120 })).toEqual({ accepted: true, reason: null, card: null })

  const refused = await setupHost({ sessions: ['session-a'], resident: { sourceError: 'Source not found', cardError: 'no class card is open' } })
  expect(await refused.act('session-a', { action: 'open-source', id: ':core.order', member: 'absent' }))
    .toEqual({ accepted: false, reason: 'Source not found' })
  expect(await refused.act('session-a', { action: 'card' })).toEqual({ accepted: false, reason: 'no class card is open' })
})
