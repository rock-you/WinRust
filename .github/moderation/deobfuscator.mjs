/**
 * Safe, zero-dependency static PowerShell deobfuscator & expression folder.
 *
 * NEVER executes untrusted code. Runs bounded linear-time passes to uncover
 * obfuscated download cradles, URLs, and cmdlets hidden behind:
 *  - PowerShell format operator (-f): ("win{0}it.s{1}s" -f "in","b")
 *  - String concatenation ('ir'+'m') and array joins (('i','e','x') -join '')
 *  - Char/byte code arrays ([char]105, [char[]](105,114,109) -join '')
 *  - String reversal ('sbs.tiniwni'[-1..-11] -join '', RightToLeft regex)
 *  - -replace / .Replace() string mutations
 *  - Backtick stuffing (i`e`x, I`nvoke-`RestMethod) & inline block comments (<#...#>)
 *  - Simple variable constant propagation ($a='win'; $b='init.sbs'; irm "$a$b")
 *  - Alias redirection (sal x iex; sal r irm; x (r ...))
 *  - Built-in/env variable character slicing ($env:ComSpec[4,15,25], $PSHome[...], $ShellId[...])
 *  - Recursive Base64 (UTF-16LE & UTF-8), GZip, Deflate, single-byte XOR, and Hex payloads
 */

import zlib from 'node:zlib';

const KNOWN_WINDOWS_VARS = {
  comspec: 'C:\\Windows\\system32\\cmd.exe',
  pshome: 'C:\\Windows\\System32\\WindowsPowerShell\\v1.0',
  shellid: 'Microsoft.PowerShell',
  verbosepreference: 'SilentlyContinue',
  public: 'C:\\Users\\Public',
  windir: 'C:\\Windows',
  systemroot: 'C:\\Windows',
};

const PS_DOUBLE_QUOTE_SPECIAL_ESCAPES = new Set(['0', 'a', 'b', 'e', 'f', 'n', 'r', 't', 'u', 'v']);

/**
 * Parse a PowerShell single- or double-quoted string literal starting at `start`.
 * Returns null if `start` is not a quote or the string is unterminated.
 */
function parsePsStringLiteral(text, start) {
  const quote = text[start];
  if (quote !== "'" && quote !== '"') return null;

  let i = start + 1;
  let value = '';
  let hasBacktickObfuscation = false;
  const maxEnd = Math.min(text.length, start + 8192);

  while (i < maxEnd) {
    const ch = text[i];
    if (quote === "'") {
      if (ch === "'") {
        if (text[i + 1] === "'") {
          value += "'";
          i += 2;
          continue;
        }
        return { value, end: i + 1, quote, hasBacktickObfuscation: false };
      }
      value += ch;
      i += 1;
    } else {
      if (ch === '`') {
        if (i + 1 < maxEnd) {
          const next = text[i + 1];
          if (next === '"') {
            value += '"';
          } else if (next === '`') {
            value += '`';
          } else if (next === '$') {
            value += '$';
          } else if (next === 'n') {
            value += '\n';
          } else if (next === 'r') {
            value += '\r';
          } else if (next === 't') {
            value += '\t';
          } else if (PS_DOUBLE_QUOTE_SPECIAL_ESCAPES.has(next)) {
            value += '`' + next;
          } else {
            // Backtick before a non-escape character inside double quotes is ignored by PowerShell!
            if (/[A-Za-z0-9.:/_-]/.test(next)) {
              hasBacktickObfuscation = true;
            }
            value += next;
          }
          i += 2;
          continue;
        }
      }
      if (ch === '"') {
        if (text[i + 1] === '"') {
          value += '"';
          i += 2;
          continue;
        }
        return { value, end: i + 1, quote, hasBacktickObfuscation };
      }
      value += ch;
      i += 1;
    }
  }
  return null;
}

/**
 * Quote a folded string as a PowerShell single-quoted literal (safe against interpolation).
 */
function toPsSingleQuote(str) {
  return `'${str.replace(/'/g, "''")}'`;
}

/**
 * Strip PowerShell inline block comments (<# ... #>) and line continuations (`\n).
 */
function stripPsCommentsAndContinuations(text, stats) {
  let out = '';
  let i = 0;
  while (i < text.length) {
    const start = text.indexOf('<#', i);
    if (start === -1) {
      out += text.slice(i);
      break;
    }
    const end = text.indexOf('#>', start + 2);
    if (end === -1) {
      out += text.slice(i);
      break;
    }
    out += text.slice(i, start) + ' ';
    stats.inlineBlockComments += 1;
    i = end + 2;
  }
  // PowerShell line continuation: backtick followed by optional spaces and newline
  out = out.replace(/`[ \t]*\r?\n/g, ' ');
  return out;
}

/**
 * Strip PowerShell backtick obfuscation inside tokens (e.g., i`e`x, I`nvoke-`RestMethod)
 * and inside double-quoted strings (e.g., "h`t`t`p://e`v`i`l.s`b`s").
 *
 * When `inCodeBlock` is false, preserves Markdown inline code backticks (`git status`).
 */
function stripBacktickObfuscation(text, inCodeBlock, stats) {
  let out = '';
  let i = 0;
  let inSingle = false;
  let inDouble = false;

  while (i < text.length) {
    const ch = text[i];

    if (inSingle) {
      out += ch;
      if (ch === "'") {
        if (text[i + 1] === "'") {
          out += "'";
          i += 2;
          continue;
        }
        inSingle = false;
      }
      i += 1;
      continue;
    }

    if (inDouble) {
      if (ch === '`' && i + 1 < text.length) {
        const next = text[i + 1];
        if (!PS_DOUBLE_QUOTE_SPECIAL_ESCAPES.has(next) && next !== '"' && next !== '$' && next !== '`') {
          // Counted only inside a word: a lone `"` in prose makes every later `code` look quoted
          if (/[A-Za-z0-9]/.test(next) && /[A-Za-z0-9]/.test(text[i - 1])) {
            stats.backtickStuffingCount += 1;
          }
          out += next;
          i += 2;
          continue;
        }
        out += ch + next;
        i += 2;
        continue;
      }
      out += ch;
      if (ch === '"') {
        if (text[i + 1] === '"') {
          out += '"';
          i += 2;
          continue;
        }
        inDouble = false;
      }
      i += 1;
      continue;
    }

    // Outside quotes
    if (ch === "'" && (i === 0 || !/[A-Za-z0-9]/.test(text[i - 1]))) {
      inSingle = true;
      out += ch;
      i += 1;
      continue;
    }
    if (ch === '"') {
      inDouble = true;
      out += ch;
      i += 1;
      continue;
    }

    if (ch === '`' && i + 1 < text.length) {
      const prev = i > 0 ? text[i - 1] : '';
      const next = text[i + 1];
      const prevIsId =
        /[A-Za-z0-9_:-]/.test(prev) ||
        (prev === '.' && i >= 2 && /[A-Za-z0-9]/.test(text[i - 2]));
      const nextIsId =
        /[A-Za-z0-9_:-]/.test(next) ||
        (next === '.' && i + 2 < text.length && /[A-Za-z0-9]/.test(text[i + 2]));

      // Intra-token backtick: e.g. i`e`x, I`nvoke-`RestMethod, -e`nc, ht`tps://, Net.`WebClient
      // (Preserves Markdown inline code ending at sentence punctuation like `ripgrep`.)
      if (prevIsId && nextIsId) {
        // `A`-`Z` and `topbar`: are Markdown, so only a tick between two letters or digits counts
        if (/[A-Za-z0-9]/.test(prev) && /[A-Za-z0-9]/.test(next)) stats.backtickStuffingCount += 1;
        out += next;
        i += 2;
        continue;
      }

      // Inside a fenced code block (where Markdown inline backticks do NOT apply),
      // leading backticks like `iex or (`irm ...) are also PowerShell escape noise!
      // Not counted: JavaScript templates and Markdown samples start words with one too.
      if (inCodeBlock && nextIsId && (i === 0 || /[\s(|;&.@,=-]/.test(prev))) {
        out += next;
        i += 2;
        continue;
      }
    }

    out += ch;
    i += 1;
  }

  return out;
}

/**
 * Fold PowerShell char-code and byte-array string constructions:
 *  - [char]105 / [char]0x69 -> 'i'
 *  - [char[]](105,114,109) -join '' -> 'irm'
 *  - -join ([char[]](105,114,109)) -> 'irm'
 *  - ([int[]]@(105,101,120) | %{[char]$_}) -join '' -> 'iex'
 *  - [Text.Encoding]::UTF8.GetString(@(105,114,109)) -> 'irm'
 */
function parseNumericCodeList(listText) {
  const parts = listText.split(',');
  if (parts.length < 2 || parts.length > 512) return null;
  const chars = [];
  for (const raw of parts) {
    const t = raw.trim();
    if (!t) continue;
    let num;
    if (/^0x[0-9a-fA-F]{1,4}$/.test(t)) {
      num = Number.parseInt(t, 16);
    } else if (/^[0-9]{1,5}$/.test(t)) {
      num = Number.parseInt(t, 10);
    } else {
      return null;
    }
    if (num < 9 || num > 0xffff) return null;
    chars.push(String.fromCharCode(num));
  }
  return chars.length >= 2 ? chars.join('') : null;
}

function foldCharCodesAndArrays(text, stats) {
  let out = text;

  // 1. [char]105 or [char]0x69
  out = out.replace(/\[(?:system\.)?char\]\s*\(?\s*(0x[0-9a-fA-F]{1,4}|[0-9]{2,5})\s*\)?/gi, (m, numStr) => {
    const code = numStr.toLowerCase().startsWith('0x')
      ? Number.parseInt(numStr, 16)
      : Number.parseInt(numStr, 10);
    if (code >= 9 && code <= 0x7e) {
      stats.charCodeCount += 1;
      return toPsSingleQuote(String.fromCharCode(code));
    }
    return m;
  });

  // 2. [char[]](...) -join ''  OR  -join ([char[]](...))  OR  [string]::new([char[]](...))
  out = out.replace(
    /(?:-join\s*\(?\s*)?\[(?:system\.)?char\[\]\]\s*@?\(\s*([0-9a-fA-FxX,\s]{3,4096})\s*\)(?:\s*-join\s*(?:''|""))?\)?/gi,
    (m, list) => {
      const decoded = parseNumericCodeList(list);
      if (decoded) {
        stats.charArrayResolved.push(decoded);
        return toPsSingleQuote(decoded);
      }
      return m;
    },
  );

  // 3. ((105,101,120) | % { [char]$_ }) -join ''  OR  (105,101,120 | ForEach-Object {[char]$_}) -join ''
  out = out.replace(
    /\(?\s*@?\(\s*([0-9a-fA-FxX,\s]{3,4096})\s*\)\s*\|\s*(?:%|foreach(?:-object)?)\s*\{\s*\[(?:system\.)?char\]\s*\$_\s*\}\s*\)?(?:\s*-join\s*(?:''|""))?/gi,
    (m, list) => {
      const decoded = parseNumericCodeList(list);
      if (decoded) {
        stats.charArrayResolved.push(decoded);
        return toPsSingleQuote(decoded);
      }
      return m;
    },
  );

  // 4. [Text.Encoding]::(UTF8|ASCII|Unicode).GetString(@(105,114,109))
  out = out.replace(
    /\[(?:system\.)?text\.encoding\]::(utf8|ascii|default)\s*\.\s*getstring\s*\(\s*(?:\[byte\[\]\])?\s*@?\(\s*([0-9a-fA-FxX,\s]{3,4096})\s*\)\s*\)/gi,
    (m, _enc, list) => {
      const decoded = parseNumericCodeList(list);
      if (decoded) {
        stats.charArrayResolved.push(decoded);
        return toPsSingleQuote(decoded);
      }
      return m;
    },
  );

  // 5. -join ('i','e','x')  or  ('i','e','x') -join ''
  out = out.replace(
    /-join\s*\(\s*((?:(?:'[^']{0,64}'|"[^"]{0,64}")\s*,\s*){1,64}(?:'[^']{0,64}'|"[^"]{0,64}"))\s*\)/gi,
    (m, items) => {
      const parts = [];
      let idx = 0;
      while (idx < items.length) {
        while (idx < items.length && /[\s,]/.test(items[idx])) idx += 1;
        if (idx >= items.length) break;
        const parsed = parsePsStringLiteral(items, idx);
        if (!parsed) return m;
        parts.push(parsed.value);
        idx = parsed.end;
      }
      if (parts.length >= 2) {
        const joined = parts.join('');
        stats.arrayJoinResolved.push(joined);
        return toPsSingleQuote(joined);
      }
      return m;
    },
  );

  out = out.replace(
    /\(?\s*((?:(?:'[^']{0,64}'|"[^"]{0,64}")\s*,\s*){1,64}(?:'[^']{0,64}'|"[^"]{0,64}"))\s*\)?\s*-join\s*(?:''|"")/gi,
    (m, items) => {
      const parts = [];
      let idx = 0;
      while (idx < items.length) {
        while (idx < items.length && /[\s,]/.test(items[idx])) idx += 1;
        if (idx >= items.length) break;
        const parsed = parsePsStringLiteral(items, idx);
        if (!parsed) return m;
        parts.push(parsed.value);
        idx = parsed.end;
      }
      if (parts.length >= 2) {
        const joined = parts.join('');
        stats.arrayJoinResolved.push(joined);
        return toPsSingleQuote(joined);
      }
      return m;
    },
  );

  return out;
}

/**
 * Evaluate PowerShell string reversals:
 *  - 'sbs.tiniwni'[-1..-11] -join ''  /  -join 'sbs.tiniwni'[-1..-11]
 *  - [regex]::Matches('mri','.','RightToLeft') -join ''
 */
function foldStringReversals(text, stats) {
  let out = text;

  // 'abc'[-1..-3] -join ''  or  -join 'abc'[-1..-3]  or  ('abc'[2..0] -join '')
  out = out.replace(
    /(?:-join\s*\(?\s*)?(?:'([^'\r\n]{2,256})'|"([^"\r\n]{2,256})")\s*\[\s*(?:-\d+\.\.-\d+|\d+\.\.0)\s*\](?:\s*-join\s*(?:''|""))?\)?/gi,
    (m, sq, dq) => {
      const raw = sq ?? dq;
      const reversed = [...raw].reverse().join('');
      stats.reversedStrings.push(reversed);
      return toPsSingleQuote(reversed);
    },
  );

  // [regex]::Matches('mri', '.', 'RightToLeft') -join ''
  out = out.replace(
    /\(?\s*\[regex\]::matches\s*\(\s*(?:'([^'\r\n]{2,256})'|"([^"\r\n]{2,256})")\s*,\s*['"]\.['"]\s*,\s*['"]righttoleft['"]\s*\)\s*\)?(?:\s*-join\s*(?:''|""))?/gi,
    (m, sq, dq) => {
      const raw = sq ?? dq;
      const reversed = [...raw].reverse().join('');
      stats.reversedStrings.push(reversed);
      return toPsSingleQuote(reversed);
    },
  );

  // [array]::Reverse(...) pattern marker (when literal assigned right before)
  out = out.replace(
    /\$([A-Za-z_][A-Za-z0-9_]{0,20})\s*=\s*(?:'([^'\r\n]{2,256})'|"([^"\r\n]{2,256})")\.ToCharArray\(\)\s*;\s*\[(?:system\.)?array\]::Reverse\(\s*\$\1\s*\)\s*;\s*(?:-join\s*\$\1|\$\1\s*-join\s*(?:''|""))/gi,
    (_m, _v, sq, dq) => {
      const raw = sq ?? dq;
      const reversed = [...raw].reverse().join('');
      stats.reversedStrings.push(reversed);
      return toPsSingleQuote(reversed);
    },
  );

  return out;
}

/**
 * Inline-fold [Text.Encoding]::(UTF8|ASCII|Unicode|Default).GetString([Convert]::FromBase64String('...'))
 * so embedded Base64 URLs or cmdlets fold directly into surrounding expressions.
 */
function foldInlineEncodedStrings(text, stats) {
  let out = text;

  out = out.replace(
    /\[(?:system\.)?text\.encoding\]::(utf8|ascii|unicode|default)\s*\.\s*getstring\s*\(\s*\[(?:system\.)?convert\]::frombase64string\s*\(\s*['"]([A-Za-z0-9+/=\s]{8,4096})['"]\s*\)\s*\)/gi,
    (m, enc, rawB64) => {
      const cleaned = rawB64.replace(/\s+/g, '');
      const padded = cleaned + '='.repeat((4 - (cleaned.length % 4)) % 4);
      if (!/^[A-Za-z0-9+/]+=*$/.test(padded)) return m;
      try {
        const buf = Buffer.from(padded, 'base64');
        const decoded =
          enc.toLowerCase() === 'unicode' ? buf.toString('utf16le') : buf.toString('utf8');
        if (decoded.length > 0 && printableRatio(decoded) >= 0.75) {
          stats.inlineBase64Resolved.push(decoded);
          return toPsSingleQuote(decoded);
        }
      } catch {
        // Ignore invalid base64
      }
      return m;
    },
  );

  return out;
}

/**
 * Fold adjacent string concatenations ('a' + 'b' + "c") using a linear scanner.
 */
function foldStringConcatenation(text, stats) {
  let out = '';
  let i = 0;

  while (i < text.length) {
    const ch = text[i];
    if (ch === "'" || ch === '"') {
      const first = parsePsStringLiteral(text, i);
      if (!first) {
        out += ch;
        i += 1;
        continue;
      }

      // Check if followed by + <stringLiteral> (possibly multiple times)
      let combined = first.value;
      let cursor = first.end;
      let count = 1;
      let hasInterpolationRisk = first.quote === '"' && /\$[A-Za-z_{]/.test(first.value);

      while (cursor < text.length) {
        let j = cursor;
        while (j < text.length && /\s/.test(text[j])) j += 1;
        if (text[j] !== '+') break;
        j += 1;
        while (j < text.length && /\s/.test(text[j])) j += 1;
        const nextStr = parsePsStringLiteral(text, j);
        if (!nextStr) break;
        if (nextStr.quote === '"' && /\$[A-Za-z_{]/.test(nextStr.value)) {
          hasInterpolationRisk = true;
        }
        combined += nextStr.value;
        cursor = nextStr.end;
        count += 1;
      }

      if (count >= 2 && !hasInterpolationRisk) {
        stats.concatResolved.push(combined);
        out += toPsSingleQuote(combined);
        i = cursor;
        continue;
      }

      out += text.slice(i, first.end);
      i = first.end;
      continue;
    }

    out += ch;
    i += 1;
  }

  return out;
}

/**
 * Unwrap parenthesized single string literals: ("wininit.sbs") -> "wininit.sbs"
 * while preserving syntactic spacing when preceded by an identifier (e.g. irm('a') -> irm 'a').
 */
function unwrapParenthesizedStrings(text) {
  let out = '';
  let i = 0;
  while (i < text.length) {
    if (text[i] === '(') {
      let j = i + 1;
      while (j < text.length && /\s/.test(text[j])) j += 1;
      const str = parsePsStringLiteral(text, j);
      if (str) {
        let k = str.end;
        while (k < text.length && /\s/.test(text[k])) k += 1;
        if (text[k] === ')') {
          // Keep instance (.Method('arg')) and static (::Method('arg')) method calls intact!
          const prevNonSpace = out.trimEnd();
          const isMethodCall =
            /(?:\.|::)[A-Za-z0-9_]+$/.test(prevNonSpace) && out.length === prevNonSpace.length;
          if (!isMethodCall) {
            const needSpace = out.length > 0 && /[A-Za-z0-9_]/.test(out[out.length - 1]);
            out += (needSpace ? ' ' : '') + text.slice(j, str.end);
            i = k + 1;
            continue;
          }
        }
      }
    }
    out += text[i];
    i += 1;
  }
  return out;
}

/**
 * Evaluate PowerShell -f format operator expressions:
 *   "win{0}it.s{1}s" -f "in","b"  ->  'wininit.sbs'
 *   "{1}{0}" -f 'ex','i'          ->  'iex'
 *
 * Uses a linear scanner (immune to ReDoS) and supports single/double quotes,
 * numeric literals, commas inside string arguments, and arbitrary whitespace.
 */
function foldFormatOperators(text, stats) {
  let out = '';
  let i = 0;

  while (i < text.length) {
    const ch = text[i];
    if (ch !== "'" && ch !== '"') {
      out += ch;
      i += 1;
      continue;
    }

    const fmt = parsePsStringLiteral(text, i);
    if (!fmt) {
      out += ch;
      i += 1;
      continue;
    }

    // Check for `-f` operator immediately following the string literal
    let j = fmt.end;
    while (j < text.length && /\s/.test(text[j])) j += 1;

    if (
      text[j] === '-' &&
      (text[j + 1] === 'f' || text[j + 1] === 'F') &&
      j + 2 < text.length &&
      /[\s'"(@0-9]/.test(text[j + 2])
    ) {
      let k = j + 2;
      while (k < text.length && /\s/.test(text[k])) k += 1;

      // Support optional array grouping: -f ("in","b") or -f @("in","b")
      let wrappedArgs = false;
      if (text[k] === '@' && text[k + 1] === '(') {
        wrappedArgs = true;
        k += 2;
      } else if (text[k] === '(') {
        wrappedArgs = true;
        k += 1;
      }

      const args = [];
      let valid = true;

      while (k < text.length && args.length < 32) {
        while (k < text.length && /\s/.test(text[k])) k += 1;
        if (k >= text.length) {
          valid = false;
          break;
        }

        let argEnd = k;
        if (text[k] === "'" || text[k] === '"') {
          const argStr = parsePsStringLiteral(text, k);
          if (!argStr) {
            valid = false;
            break;
          }
          args.push(argStr.value);
          argEnd = argStr.end;
        } else {
          const numMatch = /^(0x[0-9a-fA-F]+|-?[0-9]+(?:\.[0-9]+)?)/.exec(text.slice(k, k + 32));
          if (!numMatch) {
            valid = false;
            break;
          }
          args.push(numMatch[1]);
          argEnd = k + numMatch[1].length;
        }

        k = argEnd;
        let nextToken = k;
        while (nextToken < text.length && /\s/.test(text[nextToken])) nextToken += 1;
        if (text[nextToken] === ',') {
          k = nextToken + 1;
          continue;
        }
        if (wrappedArgs) {
          if (text[nextToken] === ')') {
            k = nextToken + 1;
          } else {
            valid = false;
          }
        }
        break;
      }

      if (valid && args.length > 0 && /\{\d+(?:[,:][^}]*)?\}/.test(fmt.value)) {
        const resolved = fmt.value.replace(/\{(\d+)(?:[,:]([^}]*))?\}/g, (ph, idxStr, spec) => {
          const idx = Number.parseInt(idxStr, 10);
          if (idx < 0 || idx >= args.length) return ph;
          const val = args[idx];
          if (spec && /^x\d*$/i.test(spec.trim()) && /^-?\d+$/.test(val)) {
            const hex = Number.parseInt(val, 10).toString(16);
            return spec[0] === 'X' ? hex.toUpperCase() : hex;
          }
          return val;
        });

        stats.formatResolved.push({
          template: fmt.value,
          args,
          resolved,
        });

        out += toPsSingleQuote(resolved);
        i = k;
        continue;
      }
    }

    out += text.slice(i, fmt.end);
    i = fmt.end;
  }

  return out;
}

/**
 * Strip CMD caret obfuscation (e.g., p^o^w^e^r^s^h^e^l^l, m^s^h^t^a, c^u^r^l).
 * Preserves mathematical exponentiation like `2^32` or `O(n^2)` by requiring
 * at least one caret between letters or multiple carets inside a single token.
 */
function stripCmdCaretObfuscation(text, stats) {
  if (!text.includes('^')) return text;
  // Linear non-backtracking scan over single tokens containing at least one caret
  return text.replace(/[A-Za-z0-9_^.:/-]{3,200}/g, (token) => {
    if (!token.includes('^')) return token;
    const carets = (token.match(/\^/g) || []).length;
    if (carets >= 2 || /[A-Za-z]\^[A-Za-z]/.test(token)) {
      stats.caretStuffingCount += carets;
      return token.replace(/\^/g, '');
    }
    return token;
  });
}

/**
 * Fold [uri]::UnescapeDataString('...') and HttpUtility::UrlDecode('...')
 * used to hide URLs or cmdlets behind percent-encoding.
 */
function foldUrlUnescape(text, stats) {
  return text.replace(
    /\[(?:system\.)?(?:uri|web\.httputility|net\.webutility)\]::(?:unescapedatastring|urldecode)\s*\(\s*['"]([^'"\r\n]{3,1024})['"]\s*\)/gi,
    (m, encoded) => {
      try {
        const decoded = decodeURIComponent(encoded.replace(/\+/g, ' '));
        if (decoded !== encoded && printableRatio(decoded) >= 0.75) {
          stats.urlDecodedResolved.push(decoded);
          return toPsSingleQuote(decoded);
        }
      } catch {
        // Ignore malformed percent-encoding
      }
      return m;
    },
  );
}

/**
 * Evaluate PowerShell -split / -join obfuscation:
 *   'winXXinit.sbs' -split 'XX' -join ''  ->  'wininit.sbs'
 */
function foldSplitJoin(text, stats) {
  return text.replace(
    /(?:'([^'\r\n]{2,512})'|"([^"\r\n]{2,512})")\s*-[ic]?split\s*(?:'([^'\r\n]{1,32})'|"([^"\r\n]{1,32})")\s*-join\s*(?:''|"")/gi,
    (m, s1, s2, d1, d2) => {
      const target = s1 ?? s2;
      const delim = d1 ?? d2;
      if (/[*+?{}()|\\]/.test(delim)) return m;
      const resolved = target.split(delim).join('');
      if (resolved !== target) {
        stats.replaceResolved.push(resolved);
        return toPsSingleQuote(resolved);
      }
      return m;
    },
  );
}
function foldStringReplacements(text, stats) {
  let out = text;

  // 'winXXXinit.sbs' -replace 'XXX',''  (supports -replace, -ireplace, -creplace)
  out = out.replace(
    /(?:'([^'\r\n]{1,512})'|"([^"\r\n]{1,512})")\s*-[ic]?replace\s*(?:'([^'\r\n]{1,64})'|"([^"\r\n]{1,64})")\s*,\s*(?:'([^'\r\n]{0,64})'|"([^"\r\n]{0,64})")/gi,
    (m, s1, s2, p1, p2, r1, r2) => {
      const target = s1 ?? s2;
      const pattern = p1 ?? p2;
      const repl = r1 ?? r2 ?? '';
      // Guard against complex/backtracking regex patterns in attacker input:
      // only evaluate literal or very simple safe character patterns.
      if (/[*+?{}()|\\]/.test(pattern) && !/^\\?[A-Za-z0-9_.\-[\]]+$/.test(pattern)) {
        return m;
      }
      try {
        const isCaseSensitive = /-creplace/i.test(m);
        const re = new RegExp(pattern, isCaseSensitive ? 'g' : 'gi');
        const resolved = target.replace(re, repl);
        if (resolved !== target) {
          stats.replaceResolved.push(resolved);
          return toPsSingleQuote(resolved);
        }
      } catch {
        // Ignore invalid regex
      }
      return m;
    },
  );

  // 'w_i_n_i_n_i_t.sbs'.Replace('_','')
  out = out.replace(
    /(?:'([^'\r\n]{1,512})'|"([^"\r\n]{1,512})")\s*\.\s*replace\s*\(\s*(?:'([^'\r\n]{1,64})'|"([^"\r\n]{1,64})")\s*,\s*(?:'([^'\r\n]{0,64})'|"([^"\r\n]{0,64})")\s*\)/gi,
    (m, s1, s2, p1, p2, r1, r2) => {
      const target = s1 ?? s2;
      const search = p1 ?? p2;
      const repl = r1 ?? r2 ?? '';
      if (!search) return m;
      const resolved = target.split(search).join(repl);
      if (resolved !== target) {
        stats.replaceResolved.push(resolved);
        return toPsSingleQuote(resolved);
      }
      return m;
    },
  );

  return out;
}

/**
 * Evaluate built-in and environment variable character-slicing tricks
 * (classic Invoke-Obfuscation: $env:ComSpec[4,15,25]-join'', $PSHome[4]+$PSHome[30]+'x', etc.).
 */
function foldEnvAndBuiltinSlicing(text, stats) {
  let out = text;

  // Match $env:ComSpec[4,15,25] or $PSHome[4] or $ShellId[1,13] or $VerbosePreference.ToString()[1,3]
  out = out.replace(
    /\$(?:env:)?([A-Za-z_][A-Za-z0-9_]{1,30})(?:\.ToString\(\))?\[\s*([0-9,\s]{1,64})\s*\](?:\s*-join\s*(?:''|""))?/gi,
    (m, varName, indexList) => {
      const key = varName.toLowerCase();
      if (key in KNOWN_WINDOWS_VARS || m.toLowerCase().startsWith('$env:')) {
        stats.envVarSlicingCount += 1;
      }
      const base = KNOWN_WINDOWS_VARS[key];
      if (!base) return m;

      const indices = indexList
        .split(',')
        .map((s) => Number.parseInt(s.trim(), 10))
        .filter((n) => Number.isInteger(n) && n >= 0 && n < base.length);
      if (indices.length === 0) return m;

      const resolved = indices.map((idx) => base[idx]).join('');
      stats.envSlicingResolved.push(resolved);
      return toPsSingleQuote(resolved);
    },
  );

  // Also detect Get-Variable '*mdr*' / (gv *mdr*).Name[3,11,2] style obfuscation
  if (/\((?:get-variable|gv|dir\s+variable:|ls\s+variable:)[^)\r\n]{1,60}\)\.name\[/i.test(out)) {
    stats.envVarSlicingCount += 1;
  }

  return out;
}

/**
 * Static constant propagation for simple variable assignments and alias definitions:
 *   $a = 'win'; $b = 'init.sbs'; irm "$a$b" | iex
 *   sv u 'wininit.sbs'; irm $u | iex
 *   sal x Invoke-Expression; sal r Invoke-RestMethod; x (r 'wininit.sbs')
 */
function propagateVariablesAndAliases(text, stats) {
  const vars = new Map();
  const aliases = new Map();

  // 1. Collect $var = 'literal' / ${var} = "literal" (only pure constant literals)
  const assignRe = /\$\{?([A-Za-z_][A-Za-z0-9_]{0,31})\}?\s*=\s*('(?:[^']|'')*'|"(?:[^"`$]|""|`.)*")/g;
  let m;
  while ((m = assignRe.exec(text)) !== null) {
    const name = m[1].toLowerCase();
    const parsed = parsePsStringLiteral(m[2], 0);
    if (parsed && parsed.value.length <= 512) {
      // Do not overwrite if already assigned differently (keep first or latest simple constant)
      vars.set(name, parsed.value);
    }
  }

  // 2. Collect `sv name 'value'` / `Set-Variable -Name name -Value 'value'`
  const svRe = /\b(?:set-variable|sv)\s+(?:-name\s+)?['"]?([A-Za-z_][A-Za-z0-9_]{0,31})['"]?\s+(?:-value\s+)?('(?:[^']|'')*'|"(?:[^"`$]|""|`.)*")/gi;
  while ((m = svRe.exec(text)) !== null) {
    const name = m[1].toLowerCase();
    const parsed = parsePsStringLiteral(m[2], 0);
    if (parsed && parsed.value.length <= 512) {
      vars.set(name, parsed.value);
    }
  }

  // 3. Collect `sal alias target` / `Set-Alias -Name x -Value iex` / `New-Alias`
  const aliasRe = /\b(?:set-alias|new-alias|sal|nal)\s+(?:-name\s+)?['"]?([A-Za-z_][A-Za-z0-9_-]{0,31})['"]?\s+(?:-value\s+)?['"]?([A-Za-z_][A-Za-z0-9_-]{1,40})['"]?/gi;
  while ((m = aliasRe.exec(text)) !== null) {
    const aliasName = m[1].toLowerCase();
    const targetName = m[2];
    aliases.set(aliasName, targetName);
    stats.aliasesDefined.push({ alias: m[1], target: targetName });
  }

  let out = text;

  // 4. Interpolate known constant variables inside double-quoted strings ("$a$b" or "https://$d/p")
  if (vars.size > 0) {
    let interpolated = '';
    let i = 0;
    while (i < out.length) {
      if (out[i] === '"') {
        const parsed = parsePsStringLiteral(out, i);
        if (parsed && /\$[A-Za-z_{]/.test(parsed.value)) {
          let changed = false;
          const replaced = parsed.value.replace(/\$\{([A-Za-z_][A-Za-z0-9_]{0,31})\}|\$([A-Za-z_][A-Za-z0-9_]{0,31})/g, (vm, b1, b2) => {
            const key = (b1 || b2).toLowerCase();
            if (vars.has(key)) {
              changed = true;
              return vars.get(key);
            }
            return vm;
          });
          if (changed) {
            stats.varsPropagatedCount += 1;
            interpolated += toPsSingleQuote(replaced);
            i = parsed.end;
            continue;
          }
        }
        if (parsed) {
          interpolated += out.slice(i, parsed.end);
          i = parsed.end;
          continue;
        }
      }
      interpolated += out[i];
      i += 1;
    }
    out = interpolated;

    // 5. Substitute standalone variable reads (NOT on LHS of `=`)
    out = out.replace(
      /(?<!\w)\$\{?([A-Za-z_][A-Za-z0-9_]{0,31})\}?(?!\s*=(?!=))/g,
      (vm, name, offset, full) => {
        const key = name.toLowerCase();
        if (!vars.has(key)) return vm;
        // Skip if inside single quotes (cheap parity check on current line)
        const lineStart = full.lastIndexOf('\n', offset) + 1;
        const prefix = full.slice(lineStart, offset);
        const sqCount = (prefix.match(/'/g) || []).length;
        if (sqCount % 2 === 1) return vm;
        stats.varsPropagatedCount += 1;
        return toPsSingleQuote(vars.get(key));
      },
    );
  }

  // 6. Expand user-defined aliases in command position (after start, newline, ;, |, (, &, .)
  if (aliases.size > 0) {
    for (const [aliasName, targetName] of aliases.entries()) {
      const escaped = aliasName.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
      // Only replace AFTER the alias definition statement (skip the `sal <alias> <target>` itself)
      const cmdRe = new RegExp(`((?:^|[\\r\\n;|(&.])\\s*)${escaped}(?=[\\s(|;\\r\\n]|$)`, 'gi');
      out = out.replace(cmdRe, (match, prefix, offset, full) => {
        // Don't rewrite the definition itself
        const before = full.slice(Math.max(0, offset - 30), offset);
        if (/\b(?:set-alias|new-alias|sal|nal)\s+(?:-name\s+)?$/i.test(before)) {
          return match;
        }
        return `${prefix}${targetName}`;
      });
    }
  }

  return out;
}

/**
 * Evaluate whether decoded text looks like plausible human/script ASCII/UTF-8 text.
 */
function printableRatio(str) {
  if (!str || str.length === 0) return 0;
  let printable = 0;
  for (let i = 0; i < str.length; i++) {
    const code = str.charCodeAt(i);
    if (
      code === 9 ||
      code === 10 ||
      code === 13 ||
      (code >= 32 && code <= 126)
    ) {
      printable += 1;
    }
  }
  return printable / str.length;
}

/**
 * Safely decode a Base64 string into UTF-16LE, UTF-8, GZip, Deflate, or single-byte XOR text.
 */
function tryDecodeBase64Blob(b64Raw, contextText, maxDecompressedBytes) {
  const cleaned = b64Raw.replace(/\s+/g, '');
  if (cleaned.length < 12 || cleaned.length > 32768) return [];
  // Normalize padding
  const padded = cleaned + '='.repeat((4 - (cleaned.length % 4)) % 4);
  if (!/^[A-Za-z0-9+/]+=*$/.test(padded)) return [];

  let buf;
  try {
    buf = Buffer.from(padded, 'base64');
  } catch {
    return [];
  }
  if (buf.length < 6) return [];

  const results = [];

  // 1. Check GZip magic bytes (1f 8b)
  if (buf.length >= 10 && buf[0] === 0x1f && buf[1] === 0x8b) {
    try {
      const gunzipped = zlib.gunzipSync(buf, { maxOutputLength: maxDecompressedBytes });
      const text = gunzipped.toString('utf8');
      if (printableRatio(text) >= 0.7) {
        results.push({ encoding: 'gzip-base64', text });
      }
    } catch {
      // Truncated or oversized gzip
    }
  }

  // 2. Check Deflate if context mentions DeflateStream
  if (/deflatestream/i.test(contextText)) {
    for (const fn of [zlib.inflateRawSync, zlib.inflateSync]) {
      try {
        const inflated = fn(buf, { maxOutputLength: maxDecompressedBytes });
        const text = inflated.toString('utf8');
        if (printableRatio(text) >= 0.7) {
          results.push({ encoding: 'deflate-base64', text });
          break;
        }
      } catch {
        // Not raw/zlib deflate
      }
    }
  }

  // 3. Check UTF-16LE (standard PowerShell -EncodedCommand encoding: null bytes in odd positions)
  if (buf.length >= 8 && buf.length % 2 === 0) {
    let oddNulls = 0;
    const pairs = Math.min(buf.length / 2, 128);
    for (let i = 0; i < pairs; i++) {
      if (buf[i * 2 + 1] === 0) oddNulls += 1;
    }
    if (oddNulls / pairs >= 0.6) {
      const utf16 = buf.toString('utf16le');
      if (printableRatio(utf16) >= 0.75) {
        results.push({ encoding: 'utf16le-base64', text: utf16 });
      }
    }
  }

  // 4. Plain UTF-8 / ASCII
  const utf8 = buf.toString('utf8');
  if (printableRatio(utf8) >= 0.8 && !results.some((r) => r.text === utf8)) {
    results.push({ encoding: 'utf8-base64', text: utf8 });
  }

  // 5. Single-byte XOR if context mentions `-bxor <key>`
  const xorMatch = /-bxor\s*(0x[0-9a-fA-F]{1,2}|[0-9]{1,3})\b/i.exec(contextText);
  if (xorMatch) {
    const key = xorMatch[1].toLowerCase().startsWith('0x')
      ? Number.parseInt(xorMatch[1], 16)
      : Number.parseInt(xorMatch[1], 10);
    if (key > 0 && key <= 255) {
      const xored = Buffer.alloc(buf.length);
      for (let i = 0; i < buf.length; i++) {
        xored[i] = buf[i] ^ key;
      }
      const xUtf8 = xored.toString('utf8');
      if (printableRatio(xUtf8) >= 0.8) {
        results.push({ encoding: 'xor-base64', text: xUtf8 });
      }
    }
  }

  return results;
}

/**
 * Extract and decode Base64 and Hex payloads embedded in PowerShell or shell commands.
 */
function extractEncodedPayloads(text, maxDecompressedBytes) {
  const payloads = [];
  const seen = new Set();

  const addPayload = (source, rawBlob, decodedList) => {
    const key = `${source}:${rawBlob.slice(0, 48)}`;
    if (seen.has(key)) return;
    seen.add(key);
    payloads.push({
      source,
      rawLength: rawBlob.length,
      decoded: decodedList,
    });
  };

  // 1. PowerShell -EncodedCommand (accepts any unambiguous prefix: -e, -ec, -en, -enc, ..., -encodedcommand, or /enc)
  const encCmdRe =
    /\b(?:powershell(?:\.exe)?|pwsh(?:\.exe)?)\b[^\r\n]{0,200}?(?:^|[\s'"])[-/](?:e(?:c|n(?:c(?:o(?:d(?:e(?:d(?:c(?:o(?:m(?:m(?:a(?:n(?:d)?)?)?)?)?)?)?)?)?)?)?)?)?)\s+['"]?([A-Za-z0-9+/=]{12,16384})['"]?/gi;
  let m;
  while ((m = encCmdRe.exec(text)) !== null) {
    const blob = m[1];
    // Guard against false matching `-e` with normal short flags or non-base64 words like `-e test`
    if (blob.length >= 16 || /[+/=]/.test(blob)) {
      const decoded = tryDecodeBase64Blob(blob, text, maxDecompressedBytes);
      addPayload('encoded-command', blob, decoded);
    }
  }

  // 2. [Convert]::FromBase64String('...')
  const fromB64Re =
    /\[(?:system\.)?convert\]::frombase64string\s*\(\s*['"]([A-Za-z0-9+/=\s]{12,16384})['"]\s*\)/gi;
  while ((m = fromB64Re.exec(text)) !== null) {
    const blob = m[1].replace(/\s+/g, '');
    const decoded = tryDecodeBase64Blob(blob, text, maxDecompressedBytes);
    addPayload('from-base64', blob, decoded);
  }

  // 3. echo <b64> | base64 -d / --decode (cross-platform bot payloads)
  const shellB64Re =
    /\b(?:echo|printf)\s+(?:-[ne]+\s+)?['"]?([A-Za-z0-9+/=]{12,16384})['"]?\s*\|\s*base64\s+(?:-d|-D|--decode)\b/gi;
  while ((m = shellB64Re.exec(text)) !== null) {
    const blob = m[1];
    const decoded = tryDecodeBase64Blob(blob, text, maxDecompressedBytes);
    addPayload('shell-base64', blob, decoded);
  }

  // 4. [Convert]::FromHexString('696578...')
  const fromHexRe =
    /\[(?:system\.)?convert\]::fromhexstring\s*\(\s*['"]([0-9a-fA-F]{8,8192})['"]\s*\)/gi;
  while ((m = fromHexRe.exec(text)) !== null) {
    const hex = m[1];
    if (hex.length % 2 === 0) {
      const decodedStr = Buffer.from(hex, 'hex').toString('utf8');
      if (printableRatio(decodedStr) >= 0.75) {
        addPayload('from-hex', hex, [{ encoding: 'hex', text: decodedStr }]);
      }
    }
  }

  return payloads;
}

/**
 * Run bounded fixed-point static PowerShell deobfuscation on `input`.
 * Returns the simplified text, all resolved obfuscated artifacts, and recursively decoded payloads.
 */
export function deobfuscatePowerShell(input, options = {}) {
  const maxPasses = options.maxDeobfuscationPasses ?? 8;
  const maxDecodeDepth = options.maxDecodeDepth ?? 3;
  const maxDecompressedBytes = options.maxDecompressedBytes ?? 65536;
  const inCodeBlock = options.inCodeBlock ?? false;
  const depth = options.depth ?? 0;

  const stats = {
    inlineBlockComments: 0,
    backtickStuffingCount: 0,
    caretStuffingCount: 0,
    charCodeCount: 0,
    charArrayResolved: [],
    arrayJoinResolved: [],
    reversedStrings: [],
    concatResolved: [],
    formatResolved: [],
    replaceResolved: [],
    urlDecodedResolved: [],
    inlineBase64Resolved: [],
    envVarSlicingCount: 0,
    envSlicingResolved: [],
    varsPropagatedCount: 0,
    aliasesDefined: [],
    passesExecuted: 0,
  };

  if (!input || typeof input !== 'string') {
    return { text: '', stats, decodedPayloads: [] };
  }

  let current = stripPsCommentsAndContinuations(input, stats);
  current = stripBacktickObfuscation(current, inCodeBlock, stats);
  current = stripCmdCaretObfuscation(current, stats);

  for (let pass = 0; pass < maxPasses; pass++) {
    const before = current;
    stats.passesExecuted = pass + 1;

    current = foldEnvAndBuiltinSlicing(current, stats);
    current = foldCharCodesAndArrays(current, stats);
    current = foldStringReversals(current, stats);
    current = foldStringConcatenation(current, stats);
    current = foldFormatOperators(current, stats);
    current = foldSplitJoin(current, stats);
    current = foldStringReplacements(current, stats);
    current = foldUrlUnescape(current, stats);
    current = foldInlineEncodedStrings(current, stats);
    current = unwrapParenthesizedStrings(current);
    current = propagateVariablesAndAliases(current, stats);

    if (current === before) break;
  }

  // Extract and recursively deobfuscate Base64 / GZip / Deflate / Hex / XOR payloads
  const rawPayloads = extractEncodedPayloads(current, maxDecompressedBytes);
  const decodedPayloads = [];

  for (const item of rawPayloads) {
    const children = [];
    if (depth < maxDecodeDepth) {
      for (const dec of item.decoded) {
        const sub = deobfuscatePowerShell(dec.text, {
          ...options,
          inCodeBlock: true,
          depth: depth + 1,
        });
        children.push({
          encoding: dec.encoding,
          rawText: dec.text,
          deobfuscatedText: sub.text,
          stats: sub.stats,
          nestedPayloads: sub.decodedPayloads,
        });
      }
    }
    decodedPayloads.push({
      source: item.source,
      rawLength: item.rawLength,
      decoded: children,
    });
  }

  return {
    text: current,
    stats,
    decodedPayloads,
  };
}
