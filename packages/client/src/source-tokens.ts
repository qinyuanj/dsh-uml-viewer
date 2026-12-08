export const SOURCE_LINE_SOFT_LIMIT = 4096

export type SourceTokenKind = 'keyword' | 'string' | 'comment' | 'ink'

export interface SourceToken {
  text: string
  kind: SourceTokenKind
}

const KEYWORDS: ReadonlySet<string> = new Set(
  'and break do else elseif end false for function if in local nil not or repeat return then true until while class def elif except finally from import lambda None pass raise try with yield async await as const export extends interface let new public private static this throw var void fn impl match mod mut pub self struct trait use enum where loop move ref unsafe'.split(' '),
)

function isAsciiAlpha(ch: number): boolean {
  return (ch >= 65 && ch <= 90) || (ch >= 97 && ch <= 122)
}

function isAsciiAlnum(ch: number): boolean {
  return isAsciiAlpha(ch) || (ch >= 48 && ch <= 57)
}

export function indexSourceLines(text: string): Int32Array {
  let cap = 256
  let buf = new Int32Array(cap)
  let count = 1
  buf[0] = 0
  let nl = text.indexOf('\n')
  while (nl !== -1) {
    if (count === cap) {
      cap *= 2
      const next = new Int32Array(cap)
      next.set(buf)
      buf = next
    }
    buf[count++] = nl + 1
    nl = text.indexOf('\n', nl + 1)
  }
  return buf.slice(0, count)
}

export function sourceLineText(text: string, starts: Int32Array, index: number): string {
  if (index < 0 || index >= starts.length) return ''
  const start = starts[index]!
  let end = index + 1 < starts.length ? starts[index + 1]! - 1 : text.length
  if (end > start && text.charCodeAt(end - 1) === 13) end -= 1
  const raw = text.slice(start, end)
  return raw.includes('\t') ? raw.replaceAll('\t', '  ') : raw
}

export function tokenizeSourceLine(display: string, lang: string): SourceToken[] {
  const len = display.length
  if (len === 0) return []
  const out: SourceToken[] = []
  let inkStart = -1

  const flushInk = (to: number): void => {
    if (inkStart !== -1) {
      out.push({ text: display.slice(inkStart, to), kind: 'ink' })
      inkStart = -1
    }
  }
  const emit = (from: number, to: number, kind: Exclude<SourceTokenKind, 'ink'>): void => {
    flushInk(from)
    out.push({ text: display.slice(from, to), kind })
  }
  const markInk = (from: number): void => {
    if (inkStart === -1) inkStart = from
  }

  let i = 0
  while (i < len) {
    const ch = display.charCodeAt(i)
    const comment = (lang === 'lua' && ch === 45 && display.charCodeAt(i + 1) === 45)
      || (lang === 'python' && ch === 35)
      || ((lang === 'rust' || lang === 'typescript') && ch === 47 && display.charCodeAt(i + 1) === 47)
    if (comment) {
      emit(i, len, 'comment')
      break
    }
    if (ch === 34 || ch === 39 || ch === 96) {
      let j = i + 1
      while (j < len) {
        const c = display.charCodeAt(j)
        if (c === 92) j += 2
        else if (c === ch) { j += 1; break }
        else j += 1
      }
      const end = Math.min(j, len)
      emit(i, end, 'string')
      i = end
    } else if (isAsciiAlpha(ch) || ch === 95 || ch >= 128) {
      let j = i + 1
      while (j < len) {
        const c = display.charCodeAt(j)
        if (!isAsciiAlnum(c) && c !== 95 && c < 128) break
        j += 1
      }
      const word = display.slice(i, j)
      if (KEYWORDS.has(word)) emit(i, j, 'keyword')
      else markInk(i)
      i = j
    } else {
      markInk(i)
      i += 1
    }
  }
  flushInk(len)
  return out
}
