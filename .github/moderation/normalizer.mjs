/**
 * Unicode, homoglyph, invisible-character, smart-punctuation, HTML, and Markdown
 * normalization for GitHub comments before static PowerShell analysis.
 *
 * Zero external dependencies. Linear-time operations to resist ReDoS.
 */

// Cyrillic, Greek, and Latin-extended confusables commonly used to spoof ASCII
// command keywords (e.g., "iеx", "іrm", "рowershell", "httрs").
const CONFUSABLE_MAP = new Map([
  // Cyrillic lowercase
  ['\u0430', 'a'], // а
  ['\u0435', 'e'], // е
  ['\u043E', 'o'], // о
  ['\u0440', 'p'], // р
  ['\u0441', 'c'], // с
  ['\u0443', 'y'], // у
  ['\u0445', 'x'], // х
  ['\u0456', 'i'], // і
  ['\u0458', 'j'], // ј
  ['\u0455', 's'], // ѕ
  ['\u04BB', 'h'], // һ
  ['\u0501', 'd'], // ԁ
  ['\u051B', 'q'], // ԛ
  ['\u051D', 'w'], // ԝ
  ['\u043A', 'k'], // к
  ['\u043C', 'm'], // м
  ['\u0442', 't'], // т
  ['\u0432', 'b'], // в
  ['\u043D', 'h'], // н
  ['\u0433', 'r'], // г
  ['\u04CF', 'l'], // ӏ
  // Cyrillic uppercase
  ['\u0410', 'A'], // А
  ['\u0412', 'B'], // В
  ['\u0421', 'C'], // С
  ['\u0415', 'E'], // Е
  ['\u041D', 'H'], // Н
  ['\u0406', 'I'], // І
  ['\u0408', 'J'], // Ј
  ['\u041A', 'K'], // К
  ['\u041C', 'M'], // М
  ['\u041E', 'O'], // О
  ['\u0420', 'P'], // Р
  ['\u0405', 'S'], // Ѕ
  ['\u0422', 'T'], // Т
  ['\u0425', 'X'], // Х
  ['\u0423', 'Y'], // У
  // Greek lowercase
  ['\u03B1', 'a'], // α
  ['\u03B5', 'e'], // ε
  ['\u03B9', 'i'], // ι
  ['\u03BA', 'k'], // κ
  ['\u03BD', 'v'], // ν
  ['\u03BF', 'o'], // ο
  ['\u03C1', 'p'], // ρ
  ['\u03C4', 't'], // τ
  ['\u03C5', 'u'], // υ
  ['\u03C7', 'x'], // χ
  // Greek uppercase
  ['\u0391', 'A'], // Α
  ['\u0392', 'B'], // Β
  ['\u0395', 'E'], // Ε
  ['\u0396', 'Z'], // Ζ
  ['\u0397', 'H'], // Η
  ['\u0399', 'I'], // Ι
  ['\u039A', 'K'], // Κ
  ['\u039C', 'M'], // Μ
  ['\u039D', 'N'], // Ν
  ['\u039F', 'O'], // Ο
  ['\u03A1', 'P'], // Ρ
  ['\u03A4', 'T'], // Τ
  ['\u03A5', 'Y'], // Υ
  ['\u03A7', 'X'], // Χ
  // Latin-extended / lookalikes
  ['\u0131', 'i'], // ı (dotless i)
  ['\u0237', 'j'], // ȷ (dotless j)
  ['\u217C', 'l'], // ⅼ
  ['\u2170', 'i'], // ⅰ
  ['\uFF0F', '/'], // fullwidth slash
  ['\u2215', '/'], // division slash
  ['\u2044', '/'], // fraction slash
  ['\uFF3C', '\\'], // fullwidth backslash
  ['\u29F5', '\\'], // reverse solidus operator
]);

// PowerShell natively treats these Unicode dashes and quotes as ASCII - ' "
const SMART_PUNCTUATION_MAP = new Map([
  ['\u2010', '-'], // hyphen
  ['\u2011', '-'], // non-breaking hyphen
  ['\u2012', '-'], // figure dash
  ['\u2013', '-'], // en dash (valid PS operator/switch prefix!)
  ['\u2014', '-'], // em dash (valid PS operator/switch prefix!)
  ['\u2015', '-'], // horizontal bar (valid PS operator/switch prefix!)
  ['\u2212', '-'], // minus sign
  ['\u2018', "'"], // left single quote (valid PS quote!)
  ['\u2019', "'"], // right single quote (valid PS quote!)
  ['\u201A', "'"], // single low-9 quote (valid PS quote!)
  ['\u201B', "'"], // single high-reversed-9 quote (valid PS quote!)
  ['\u201C', '"'], // left double quote (valid PS quote!)
  ['\u201D', '"'], // right double quote (valid PS quote!)
  ['\u201E', '"'], // double low-9 quote (valid PS quote!)
  ['\u201F', '"'], // double high-reversed-9 quote (valid PS quote!)
  ['\u00A0', ' '], // NBSP
  ['\u2000', ' '],
  ['\u2001', ' '],
  ['\u2002', ' '],
  ['\u2003', ' '],
  ['\u2004', ' '],
  ['\u2005', ' '],
  ['\u2006', ' '],
  ['\u2007', ' '],
  ['\u2008', ' '],
  ['\u2009', ' '],
  ['\u200A', ' '],
  ['\u202F', ' '],
  ['\u205F', ' '],
  ['\u3000', ' '],
]);

// Zero-width, format, BiDi override, soft hyphen, and Unicode Tag characters
const BIDI_OVERRIDE_RE = /[\u202A-\u202E\u2066-\u2069]/gu;
// Only these two reorder letters. The others are normal in Arabic and Hebrew text, and
// Windows puts U+202A before a path copied from a file's Properties window.
const BIDI_REORDER_RE = /[\u202D\u202E]/u;
const STRICT_INVISIBLE_RE = /[\u00AD\u034F\u061C\u180E\u200B\u200C\u200E\u200F\u202A-\u202E\u2060-\u2069\uFEFF\u{E0000}-\u{E007F}]/gu;
// ZWJ (\u200D) and Variation Selectors (\uFE00-\uFE0F) are legitimate in emojis,
// so only count them as suspicious when placed between/next to ASCII characters.
const ASCII_ADJACENT_INVISIBLE_RE =
  /(?<=[A-Za-z0-9._:/\\|'"`-])[\u00AD\u034F\u061C\u180E\u200B-\u200F\u202A-\u202E\u2060-\u2069\uFE00-\uFE0F\uFEFF\u{E0000}-\u{E007F}]+(?=[A-Za-z0-9._:/\\|'"`-])/gu;

const INVISIBLE_INSIDE_WORD_RE =
  /(?<=[A-Za-z0-9._:/\\|-])[\u00AD\u034F\u061C\u180E\u200B-\u200F\u202A-\u202E\u2060-\u2069\uFE00-\uFE0F\uFEFF\u{E0000}-\u{E007F}]+(?=[A-Za-z0-9._:/\\|-])(?![A-Za-z]:\\)/gu;

const NAMED_HTML_ENTITIES = new Map([
  ['amp', '&'],
  ['lt', '<'],
  ['gt', '>'],
  ['quot', '"'],
  ['apos', "'"],
  ['vert', '|'],
  ['verbar', '|'],
  ['sol', '/'],
  ['bsol', '\\'],
  ['colon', ':'],
  ['period', '.'],
  ['lpar', '('],
  ['rpar', ')'],
  ['dollar', '$'],
  ['nbsp', ' '],
]);

const SENSITIVE_SPOOF_KEYWORDS = new Set([
  'iex',
  'irm',
  'iwr',
  'icm',
  'saps',
  'sal',
  'gal',
  'gcm',
  'curl',
  'wget',
  'powershell',
  'pwsh',
  'cmd',
  'mshta',
  'certutil',
  'bitsadmin',
  'rundll32',
  'regsvr32',
  'msiexec',
  'conhost',
  'wscript',
  'cscript',
  'bash',
  'http',
  'https',
  'invoke-expression',
  'invoke-restmethod',
  'invoke-webrequest',
  'invoke-command',
  'downloadstring',
  'downloadfile',
  'webclient',
  'start-process',
  'encodedcommand',
  'frombase64string',
]);

/**
 * Decode HTML numeric, hex, and common named entities.
 */
export function decodeHtmlEntities(text) {
  let entityCount = 0;
  const decoded = text.replace(
    /&(?:#([0-9]{1,7})|#x([0-9a-fA-F]{1,6})|([a-zA-Z]{2,10}));/g,
    (match, dec, hex, named) => {
      if (dec !== undefined) {
        const cp = Number.parseInt(dec, 10);
        if (cp >= 9 && cp <= 0x10ffff && cp !== 0) {
          entityCount += 1;
          return String.fromCodePoint(cp);
        }
        return match;
      }
      if (hex !== undefined) {
        const cp = Number.parseInt(hex, 16);
        if (cp >= 9 && cp <= 0x10ffff && cp !== 0) {
          entityCount += 1;
          return String.fromCodePoint(cp);
        }
        return match;
      }
      const mapped = NAMED_HTML_ENTITIES.get(named.toLowerCase());
      if (mapped !== undefined) {
        if (named.toLowerCase() !== 'amp' && named.toLowerCase() !== 'lt' && named.toLowerCase() !== 'gt' && named.toLowerCase() !== 'quot') {
          entityCount += 1;
        }
        return mapped;
      }
      return match;
    },
  );
  return { text: decoded, entityCount };
}

/**
 * Detect tokens mixing ASCII Latin characters with confusable Cyrillic/Greek characters,
 * OR pure-confusable tokens that fold directly into high-risk command keywords (e.g. "іrm" or "іех").
 */
function detectConfusableSpoofing(text) {
  const suspiciousTokens = [];
  // Split on whitespace and standard punctuation (keeping hyphens for cmdlets like Invoke-Expression)
  const tokens = text.split(/[\s()[\]{};,|"'<>+=!?]+/);
  for (const token of tokens) {
    if (!token || token.length < 2 || token.length > 80) continue;

    let hasAsciiLetter = false;
    let hasConfusable = false;
    let nonConfusableNonAscii = false;
    let folded = '';

    for (const ch of token) {
      const code = ch.codePointAt(0);
      if ((code >= 65 && code <= 90) || (code >= 97 && code <= 122)) {
        hasAsciiLetter = true;
        folded += ch;
      } else if (CONFUSABLE_MAP.has(ch)) {
        hasConfusable = true;
        folded += CONFUSABLE_MAP.get(ch);
      } else if (code > 127) {
        nonConfusableNonAscii = true;
        folded += ch;
      } else {
        folded += ch;
      }
    }

    if (!hasConfusable || nonConfusableNonAscii) continue;

    const foldedLower = folded.toLowerCase();
    // Case 1: Mixed ASCII + Cyrillic/Greek confusable in the same word. Parts are checked one by one:
    // "PR-а" and "C:\Users\Тест" are normal Russian, "Invоke-Expression" is not.
    const isMixed =
      hasAsciiLetter &&
      token
        .split(/[^\p{L}\p{N}]+/u)
        .some((part) => /[A-Za-z]/.test(part) && [...part].some((ch) => CONFUSABLE_MAP.has(ch)));
    // Case 2: Pure Cyrillic/Greek confusables spelling an exact command/protocol keyword (e.g. "іех", "іrm", "httрs")
    const isSpoofedKeyword = SENSITIVE_SPOOF_KEYWORDS.has(foldedLower);

    if (isMixed || isSpoofedKeyword) {
      suspiciousTokens.push({ original: token, folded });
      if (suspiciousTokens.length >= 20) break;
    }
  }
  return suspiciousTokens;
}

/**
 * Fold confusable characters and PowerShell smart punctuation into ASCII equivalents.
 */
function foldCharacters(text) {
  let smartPunctuationCount = 0;
  let confusableCount = 0;
  let out = '';
  for (const ch of text) {
    const smart = SMART_PUNCTUATION_MAP.get(ch);
    if (smart !== undefined) {
      if (smart !== ' ') smartPunctuationCount += 1;
      out += smart;
      continue;
    }
    const conf = CONFUSABLE_MAP.get(ch);
    if (conf !== undefined) {
      confusableCount += 1;
      out += conf;
      continue;
    }
    out += ch;
  }
  return { text: out, smartPunctuationCount, confusableCount };
}

/**
 * Extract fenced code blocks, inline code spans, and shell/PowerShell-like lines.
 */
export function extractCodeSegments(text) {
  const fenced = [];
  const inline = [];

  // Linear scan for fenced code blocks (``` or ~~~)
  const lines = text.split(/\r?\n/);
  let inFence = false;
  let fenceMarker = '';
  let fenceLang = '';
  let fenceBuf = [];

  for (const line of lines) {
    const trimmed = line.trimStart();
    if (!inFence) {
      const m = /^(`{3,}|~{3,})\s*([A-Za-z0-9_+-]*)/.exec(trimmed);
      if (m) {
        inFence = true;
        fenceMarker = m[1][0].repeat(m[1].length);
        fenceLang = (m[2] || '').toLowerCase();
        fenceBuf = [];
        continue;
      }
      // Collect inline code spans outside fenced blocks (skip single backtick escapes inside words)
      const inlineRe = /(?<![A-Za-z0-9])`([^`\r\n]{2,500})`(?![A-Za-z0-9])/g;
      let im;
      while ((im = inlineRe.exec(line)) !== null) {
        inline.push(im[1]);
      }
    } else {
      const closeRe = new RegExp(`^${fenceMarker[0]}{${fenceMarker.length},}\\s*$`);
      if (closeRe.test(trimmed)) {
        fenced.push({ lang: fenceLang, code: fenceBuf.join('\n') });
        inFence = false;
        fenceMarker = '';
        fenceLang = '';
        fenceBuf = [];
      } else {
        fenceBuf.push(line);
      }
    }
  }
  // Unclosed fence at EOF — still analyze its content!
  if (inFence && fenceBuf.length > 0) {
    fenced.push({ lang: fenceLang, code: fenceBuf.join('\n') });
  }

  return { fenced, inline };
}

/**
 * Remove HTML comments and count ones splitting alphanumeric tokens (e.g., i<!--x-->rm).
 * Operates linearly without backtracking.
 */
function stripHtmlComments(text) {
  let splitCount = 0;
  let out = '';
  let i = 0;
  while (i < text.length) {
    const start = text.indexOf('<!--', i);
    if (start === -1) {
      out += text.slice(i);
      break;
    }
    const end = text.indexOf('-->', start + 4);
    if (end === -1) {
      out += text.slice(i);
      break;
    }
    out += text.slice(i, start);
    const prev = start > 0 ? text[start - 1] : '';
    const next = end + 3 < text.length ? text[end + 3] : '';
    if (/[A-Za-z0-9._:/-]/.test(prev) && /[A-Za-z0-9._:/-]/.test(next)) {
      splitCount += 1;
    }
    i = end + 3;
  }
  return { text: out, splitCount };
}

/**
 * Strip markdown bold/italic/strikethrough formatting wrapped inside words
 * (e.g. "**ir**m" or "*i*ex") outside fenced code blocks.
 */
function stripInlineMarkdownFormatting(text) {
  // Replace **word** / __word__ / ~~word~~ when touching command letters
  return text
    .replace(/\*\*([A-Za-z0-9._:/\\|'"+ -]{1,80})\*\*/g, '$1')
    .replace(/~~([A-Za-z0-9._:/\\|'"+ -]{1,80})~~/g, '$1')
    .replace(/(?<=[A-Za-z])\*([A-Za-z0-9-]{1,20})\*(?=[A-Za-z])/g, '$1');
}

/**
 * Normalize a GitHub comment body into analysis-ready views plus evasion telemetry.
 */
export function normalizeComment(rawText, options = {}) {
  const maxInputLength = options.maxInputLength ?? 65536;
  const input = typeof rawText === 'string' ? rawText : '';
  const truncated = input.length > maxInputLength;
  const bounded = truncated ? input.slice(0, maxInputLength) : input;

  // 1. Measure BiDi overrides & invisible characters BEFORE stripping
  const bidiMatches = bounded.match(BIDI_OVERRIDE_RE);
  const bidiOverrideCount = bidiMatches && BIDI_REORDER_RE.test(bounded) ? bidiMatches.length : 0;

  // Still stripped everywhere below; counted as evasion only inside a word, not before a drive path
  const asciiAdjMatches = bounded.match(INVISIBLE_INSIDE_WORD_RE);
  const invisibleInCommandCtx = asciiAdjMatches ? asciiAdjMatches.length : 0;

  const strictInvisibleMatches = bounded.match(STRICT_INVISIBLE_RE);
  const invisibleCharCount = strictInvisibleMatches ? strictInvisibleMatches.length : 0;

  // Strip strict invisible characters + ASCII-adjacent ZWJ/variation selectors
  const invisStripped = bounded
    .replace(ASCII_ADJACENT_INVISIBLE_RE, '')
    .replace(STRICT_INVISIBLE_RE, '');

  // 2. NFKC normalization folds fullwidth ASCII (ｉｒｍ), mathematical alphanumeric
  //    symbols (𝚒𝚛𝚖 / 𝗶𝗿𝗺), superscripts, and compatibility ligatures.
  const nfkc = invisStripped.normalize('NFKC');
  const fullwidthOrMathUsed =
    /[\uFF01-\uFF5E\u{1D400}-\u{1D7FF}]/u.test(invisStripped);

  // 3. Detect confusable homoglyph spoofing BEFORE folding them away
  const mixedScriptTokens = detectConfusableSpoofing(nfkc);

  // 4. Fold confusables & PowerShell smart dashes/quotes
  const { text: normalized, smartPunctuationCount, confusableCount } = foldCharacters(nfkc);

  // 5. Produce HTML-comment-stripped, entity-decoded, markdown-deformatted view
  const { text: noHtmlComments, splitCount: htmlCommentSplits } = stripHtmlComments(normalized);
  const { text: entityDecoded, entityCount: htmlEntityCount } = decodeHtmlEntities(noHtmlComments);
  // Fold again in case HTML entities encoded smart punctuation or confusables!
  const { text: refolded } = foldCharacters(
    entityDecoded
      .replace(ASCII_ADJACENT_INVISIBLE_RE, '')
      .replace(STRICT_INVISIBLE_RE, '')
      .normalize('NFKC'),
  );
  const markdownStripped = stripInlineMarkdownFormatting(refolded);

  // 6. Extract fenced and inline code segments from normalized text
  const codeSegments = extractCodeSegments(normalized);

  // Also capture code segments from markdownStripped if HTML comments/entities hid them
  const strippedCodeSegments =
    htmlCommentSplits > 0 || htmlEntityCount > 0
      ? extractCodeSegments(markdownStripped)
      : codeSegments;

  return {
    raw: bounded,
    truncated,
    normalized,
    markdownStripped,
    codeSegments,
    strippedCodeSegments,
    evasionStats: {
      invisibleCharCount,
      invisibleInCommandCtx,
      bidiOverrideCount,
      fullwidthOrMathUsed,
      mixedScriptTokens,
      confusableCount,
      htmlCommentSplits,
      htmlEntityCount,
      smartPunctuationCount,
    },
  };
}
