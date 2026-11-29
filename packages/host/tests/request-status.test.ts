import type { RequestStatusEntry } from '@dsh-uml-viewer/contracts'
import { expect, it } from 'vitest'
import { REQUEST_STATUS_MAX_ENTRIES, RequestStatuses } from '../src/request-status.js'

const entry = (id: string, state: RequestStatusEntry['state']): RequestStatusEntry =>
  ({ id, op: 'refresh-crap', target: null, state, reason: state === 'failed' ? 'why' : null, exitCode: null })

it('bounds a session’s list, dropping the oldest finished entries before any unfinished one', () => {
  const statuses = new RequestStatuses()
  statuses.record('s', entry('waiting', 'queued'))
  for (let index = 0; index < REQUEST_STATUS_MAX_ENTRIES; index++) {
    statuses.record('s', entry(`f${index}`, index % 2 ? 'failed' : 'done'))
  }
  const list = statuses.list('s')
  expect(list).toHaveLength(REQUEST_STATUS_MAX_ENTRIES)
  expect(list[0]!.id).toBe('waiting')
  expect(list[1]!.id).toBe('f1')
})

it('replaces an entry with the same id in place and tells only that session’s listeners', () => {
  const statuses = new RequestStatuses()
  const seen: string[][] = []
  const other: unknown[] = []
  const stop = statuses.subscribe('s', list => seen.push(list.map(item => `${item.id}:${item.state}`)))
  statuses.subscribe('t', list => other.push(list))
  statuses.record('s', entry('a', 'queued'))
  statuses.record('s', entry('b', 'queued'))
  statuses.record('s', entry('a', 'done'))
  expect(seen.at(-1)).toEqual(['a:done', 'b:queued'])
  expect(other).toEqual([])
  stop()
  statuses.record('s', entry('c', 'queued'))
  expect(seen).toHaveLength(3)
})

it('dismisses a finished entry for every listener of its session, and nothing else', () => {
  const statuses = new RequestStatuses()
  const seen: string[][] = []
  statuses.subscribe('s', list => seen.push(list.map(item => `${item.id}:${item.state}`)))
  statuses.record('s', entry('a', 'failed'))
  statuses.record('s', entry('b', 'queued'))
  statuses.record('s', entry('c', 'done'))
  statuses.record('t', entry('a', 'failed'))
  expect(statuses.dismiss('s', 'a')).toBe(true)
  expect(seen.at(-1)).toEqual(['b:queued', 'c:done'])
  expect(statuses.dismiss('s', 'c')).toBe(true)
  expect(seen.at(-1)).toEqual(['b:queued'])
  const told = seen.length
  expect(statuses.dismiss('s', 'b')).toBe(false)
  expect(statuses.dismiss('s', 'zz')).toBe(false)
  expect(statuses.dismiss('s', 'a')).toBe(false)
  expect(statuses.dismiss('u', 'a')).toBe(false)
  expect(seen).toHaveLength(told)
  expect(statuses.list('s').map(item => item.id)).toEqual(['b'])
  expect(statuses.list('t').map(item => item.id)).toEqual(['a'])
})

it('does not let unkeyed calls hijack grant-keyed omit or new-proposal heads', () => {
  const statuses = new RequestStatuses()
  statuses.record('s', { id: 'g1', op: 'omit', target: { id: ':api', kind: 'class' }, state: 'queued', reason: null, exitCode: null }, 'p1')
  statuses.record('s', { id: 'q1', op: 'refresh-crap', target: { id: ':core', kind: 'component' }, state: 'queued', reason: null, exitCode: null }, 'p2')
  expect(statuses.begin('s')?.id).toBe('q1')
  expect(statuses.list('s').map(item => `${item.id}:${item.state}`)).toEqual(['g1:queued', 'q1:running'])
  expect(statuses.begin('s', 'g1')?.id).toBe('g1')
  expect(statuses.end('s', { state: 'done' }, 'g1')?.state).toBe('done')
})

it('keeps a second queued request intact when turnEnded fires after the first request completed in that turn', () => {
  const statuses = new RequestStatuses()
  statuses.record('s', entry('first', 'queued'), 'p-first')
  statuses.record('s', entry('second', 'queued'), 'p-second')
  statuses.turnStarted('s')
  statuses.claim('s', 'p-first')
  statuses.begin('s', 'first')
  statuses.end('s', { state: 'done' }, 'first')
  statuses.turnEnded('s')
  expect(statuses.list('s').map(item => `${item.id}:${item.state}`)).toEqual(['first:done', 'second:queued'])

  // Also when user/message rpcId was absent, completing a request during the turn protects the next queued request
  statuses.record('s2', entry('r1', 'queued'))
  statuses.record('s2', entry('r2', 'queued'))
  statuses.turnStarted('s2')
  statuses.begin('s2')
  statuses.end('s2', { state: 'done' }, 'r1')
  statuses.turnEnded('s2')
  expect(statuses.list('s2').map(item => `${item.id}:${item.state}`)).toEqual(['r1:done', 'r2:queued'])
})
