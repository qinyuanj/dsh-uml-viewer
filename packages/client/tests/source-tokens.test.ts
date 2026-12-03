import { describe, expect, it } from 'vitest'
import {
  indexSourceLines, SOURCE_LINE_SOFT_LIMIT, sourceLineText, tokenizeSourceLine,
} from '../src/source-tokens.js'

describe('source line indexing and tokenization', () => {
  it('indexes empty, LF, CRLF, and trailing-newline texts and expands tabs', () => {
    expect(SOURCE_LINE_SOFT_LIMIT).toBe(4096)

    const empty = indexSourceLines('')
    expect(empty.length).toBe(1)
    expect(sourceLineText('', empty, 0)).toBe('')
    expect(sourceLineText('', empty, -1)).toBe('')
    expect(sourceLineText('', empty, 1)).toBe('')

    const mixed = '\tpub fn a()\r\n\t\tlet x = 1\nlast\r\n'
    const starts = indexSourceLines(mixed)
    expect(starts.length).toBe(4)
    expect(sourceLineText(mixed, starts, 0)).toBe('  pub fn a()')
    expect(sourceLineText(mixed, starts, 1)).toBe('    let x = 1')
    expect(sourceLineText(mixed, starts, 2)).toBe('last')
    expect(sourceLineText(mixed, starts, 3)).toBe('')
  })

  it('indexes 20,000 lines cleanly in a single Int32Array pass', () => {
    const lines = Array.from({ length: 20_000 }, (_, i) => `export function op${i}(): number { return ${i} }`)
    const text = lines.join('\n')
    const starts = indexSourceLines(text)
    expect(starts).toBeInstanceOf(Int32Array)
    expect(starts.length).toBe(20_000)
    expect(sourceLineText(text, starts, 0)).toBe(lines[0])
    expect(sourceLineText(text, starts, 12_345)).toBe(lines[12_345])
    expect(sourceLineText(text, starts, 19_999)).toBe(lines[19_999])
  })

  it('tokenizes Rust, TypeScript, Python, and Lua with adjacent ink coalescing', () => {
    expect(tokenizeSourceLine('', 'rust')).toEqual([])

    expect(tokenizeSourceLine('pub fn 中文() { // 注释', 'rust')).toEqual([
      { text: 'pub', kind: 'keyword' },
      { text: ' ', kind: 'ink' },
      { text: 'fn', kind: 'keyword' },
      { text: ' 中文() { ', kind: 'ink' },
      { text: '// 注释', kind: 'comment' },
    ])

    expect(tokenizeSourceLine('export const msg = `hi \\`there\\`` // ok', 'typescript')).toEqual([
      { text: 'export', kind: 'keyword' },
      { text: ' ', kind: 'ink' },
      { text: 'const', kind: 'keyword' },
      { text: ' msg = ', kind: 'ink' },
      { text: '`hi \\`there\\``', kind: 'string' },
      { text: ' ', kind: 'ink' },
      { text: '// ok', kind: 'comment' },
    ])

    expect(tokenizeSourceLine("def greet(): return 'hi' # py", 'python')).toEqual([
      { text: 'def', kind: 'keyword' },
      { text: ' greet(): ', kind: 'ink' },
      { text: 'return', kind: 'keyword' },
      { text: ' ', kind: 'ink' },
      { text: "'hi'", kind: 'string' },
      { text: ' ', kind: 'ink' },
      { text: '# py', kind: 'comment' },
    ])

    expect(tokenizeSourceLine('local function f() return nil end -- lua', 'lua')).toEqual([
      { text: 'local', kind: 'keyword' },
      { text: ' ', kind: 'ink' },
      { text: 'function', kind: 'keyword' },
      { text: ' f() ', kind: 'ink' },
      { text: 'return', kind: 'keyword' },
      { text: ' ', kind: 'ink' },
      { text: 'nil', kind: 'keyword' },
      { text: ' ', kind: 'ink' },
      { text: 'end', kind: 'keyword' },
      { text: ' ', kind: 'ink' },
      { text: '-- lua', kind: 'comment' },
    ])
  })

  it('coalesces punctuation runs and handles unterminated strings safely', () => {
    const punct = ';'.repeat(600)
    expect(tokenizeSourceLine(punct, 'rust')).toEqual([{ text: punct, kind: 'ink' }])

    const unterminated = 'let s = "abc\\'
    const tokens = tokenizeSourceLine(unterminated, 'rust')
    expect(tokens.map(t => t.text).join('')).toBe(unterminated)
    expect(tokens).toEqual([
      { text: 'let', kind: 'keyword' },
      { text: ' s = ', kind: 'ink' },
      { text: '"abc\\', kind: 'string' },
    ])

    // Comments are language-specific: `#` is not a comment in Rust, `--` is not a comment in TS
    expect(tokenizeSourceLine('#[derive(Debug)]', 'rust')).toEqual([{ text: '#[derive(Debug)]', kind: 'ink' }])
    expect(tokenizeSourceLine('count-- // dec', 'typescript')).toEqual([
      { text: 'count-- ', kind: 'ink' },
      { text: '// dec', kind: 'comment' },
    ])
  })
})
