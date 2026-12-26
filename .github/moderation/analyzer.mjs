/**
 * Multi-signal GitHub comment moderation analyzer hardened against malicious
 * PowerShell commands, obfuscated download cradles, LOLBins, and ClickFix lures.
 *
 * Combines:
 *  1. Unicode / homoglyph / invisible-char / smart-punctuation / HTML normalization
 *  2. Static PowerShell deobfuscation (-f, concat, backticks, char codes, vars, aliases,
 *     env slicing, string reversal, Base64/GZip/Deflate/XOR/Hex recursive decoding)
 *  3. Structural & semantic detection rules with transparent rule IDs and weights
 *  4. Tamper-proof official installer URL allowlisting (new URL() verification, zero-obfuscation required)
 *  5. Safe defanging for audit logs and GitHub Actions Job Summaries
 */

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { normalizeComment } from './normalizer.mjs';
import { deobfuscatePowerShell } from './deobfuscator.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const DEFAULT_CONFIG_PATH = path.join(__dirname, 'config.json');

export function loadConfig(configPath = DEFAULT_CONFIG_PATH) {
  const raw = fs.readFileSync(configPath, 'utf8');
  return JSON.parse(raw);
}

/**
 * Defang URLs and bare hostnames so audit logs cannot be clicked accidentally.
 */
export function defangIndicator(indicator) {
  if (!indicator) return '';
  let out = String(indicator).trim();
  out = out.replace(/^https:\/\//i, 'hxxps://').replace(/^http:\/\//i, 'hxxp://');
  // Defang dots in host portion
  const schemeIdx = out.indexOf('://');
  if (schemeIdx !== -1) {
    const afterScheme = schemeIdx + 3;
    const pathIdx = out.indexOf('/', afterScheme);
    const host = pathIdx === -1 ? out.slice(afterScheme) : out.slice(afterScheme, pathIdx);
    const rest = pathIdx === -1 ? '' : out.slice(pathIdx);
    return out.slice(0, afterScheme) + host.replace(/\./g, '[.]') + rest;
  }
  const slashIdx = out.indexOf('/');
  const host = slashIdx === -1 ? out : out.slice(0, slashIdx);
  const rest = slashIdx === -1 ? '' : out.slice(slashIdx);
  return host.replace(/\./g, '[.]') + rest;
}

/**
 * Check if a host is localhost or RFC1918 / loopback private IP (avoid FP on local dev URLs).
 */
function isLocalOrPrivateHost(host) {
  const h = host.toLowerCase().replace(/^\[|\]$/g, '');
  if (h === 'localhost' || h === '::1' || h === '0.0.0.0' || h.endsWith('.local') || h.endsWith('.localhost')) {
    return true;
  }
  const m = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(h);
  if (!m) return false;
  const [a, b] = [Number(m[1]), Number(m[2])];
  if (a === 127 || a === 10 || a === 0) return true;
  if (a === 192 && b === 168) return true;
  if (a === 172 && b >= 16 && b <= 31) return true;
  if (a === 169 && b === 254) return true;
  return false;
}

function isPublicIpv4(host) {
  const m = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(host);
  if (!m) return false;
  const parts = [Number(m[1]), Number(m[2]), Number(m[3]), Number(m[4])];
  if (parts.some((p) => p > 255)) return false;
  return !isLocalOrPrivateHost(host);
}

/**
 * Parse a URL or bare host target safely into { raw, url, host, tld, isFullUrl }.
 */
function parseTarget(rawTarget) {
  const cleaned = rawTarget.trim().replace(/^['"`(]+|['"`),;]+$/g, '');
  if (!cleaned || cleaned.length > 512) return null;

  const isFullUrl = /^https?:\/\//i.test(cleaned);
  const candidate = isFullUrl ? cleaned : `http://${cleaned}`;
  try {
    const parsed = new URL(candidate);
    const host = parsed.hostname.toLowerCase();
    if (!host || !host.includes('.')) return null;
    // Reject obvious non-host code expressions like System.Net.WebClient or foo.Content
    if (
      /^(?:system|net|text|io|convert|regex|array|microsoft|management|windows|security|reflection)\./i.test(
        host,
      ) &&
      !isFullUrl
    ) {
      return null;
    }
    const labels = host.split('.');
    const tld = labels[labels.length - 1];
    if (!/^[a-z]{2,24}$/.test(tld) && !isPublicIpv4(host) && !isLocalOrPrivateHost(host)) {
      return null;
    }
    // Reject common file/property extensions when there is no scheme (e.g. .exe, .ps1, .dll, .txt, .json, .content)
    const NON_TLD_EXTENSIONS = new Set([
      'exe', 'dll', 'ps1', 'psm1', 'psd1', 'bat', 'cmd', 'vbs', 'msi', 'zip', 'rar', '7z',
      'txt', 'log', 'json', 'yaml', 'yml', 'xml', 'csv', 'md', 'js', 'mjs', 'cjs', 'ts',
      'py', 'rb', 'go', 'rs', 'cpp', 'hpp', 'java', 'cs', 'html', 'htm', 'css', 'png', 'jpg',
      'svg', 'pdf', 'tar', 'gz', 'tmp', 'bak', 'cfg', 'ini', 'env', 'lock', 'content',
      'rawcontent', 'tostring', 'length', 'value', 'name', 'downloadstring', 'downloadfile',
      'downloaddata', 'openread', 'getstring', 'frombase64string', 'invoke', 'create',
    ]);
    if (!isFullUrl && !isPublicIpv4(host) && NON_TLD_EXTENSIONS.has(tld)) {
      return null;
    }
    return {
      raw: cleaned,
      url: parsed,
      host,
      tld,
      isFullUrl,
    };
  } catch {
    return null;
  }
}

/**
 * Extract full URLs and bare domains/IPs used in command/fetch contexts.
 */
function extractCommandTargets(text, resolvedStrings = []) {
  const targets = [];
  const seen = new Set();

  const add = (raw, inFetchContext) => {
    const parsed = parseTarget(raw);
    if (!parsed) return;
    const key = `${parsed.host}${parsed.url.pathname}`;
    if (seen.has(key)) {
      // Upgrade inFetchContext if newly observed inside fetch context
      if (inFetchContext) {
        const existing = targets.find((t) => `${t.host}${t.url.pathname}` === key);
        if (existing) existing.inFetchContext = true;
      }
      return;
    }
    seen.add(key);
    targets.push({ ...parsed, inFetchContext });
  };

  // 1. All explicit http(s):// URLs
  const fullUrlRe = /https?:\/\/[^\s'"<>()[\]{}|`\\]{3,300}/gi;
  let m;
  while ((m = fullUrlRe.exec(text)) !== null) {
    const before = text.slice(Math.max(0, m.index - 140), m.index);
    const after = text.slice(m.index + m[0].length, m.index + m[0].length + 60);
    const inFetch =
      /\b(?:irm|iwr|invoke-restmethod|invoke-webrequest|downloadstring|downloadfile|downloaddata|openread|getstringasync|start-bitstransfer|curl(?:\.exe)?|wget(?:\.exe)?|mshta|certutil|bitsadmin|regsvr32|msiexec|rundll32)\b/i.test(
        before,
      ) ||
      /^\s*['")]*\s*\|\s*(?:irm|iwr|invoke-restmethod|invoke-webrequest)\b/i.test(after);
    add(m[0], inFetch);
  }

  // 2a. Explicit -Uri / -Source parameter targets (e.g. `irm -Uri 'wininit.sbs'`)
  const uriParamRe =
    /(?:^|\s)-(?:uri|u|source)\s+['"]?([A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?(?:\.[A-Za-z0-9-]{1,63})+(?::\d{1,5})?(?:\/[^\s'"|);]*)?)['"]?/gi;
  while ((m = uriParamRe.exec(text)) !== null) {
    add(m[1], true);
  }

  // 2b. Bare hostnames/IPs directly passed to PowerShell/Windows fetchers (no http:// needed in PS!)
  //     e.g. `irm 'wininit.sbs'`, `iwr -UseBasicParsing wininit.sbs/p`
  const bareAfterFetcherRe =
    /\b(?:irm|iwr|invoke-restmethod|invoke-webrequest|curl|wget|mshta|start-bitstransfer)\b(?:\s+-[A-Za-z][A-Za-z0-9-]*(?:\s+[0-9]+)?)*\s+['"]?([A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?(?:\.[A-Za-z0-9-]{1,63})+(?::\d{1,5})?(?:\/[^\s'"|);]*)?)['"]?/gi;
  while ((m = bareAfterFetcherRe.exec(text)) !== null) {
    add(m[1], true);
  }

  // 3. Bare hostnames piped INTO irm/iwr: `'wininit.sbs' | irm`
  const barePipedFetcherRe =
    /['"]([A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?(?:\.[A-Za-z0-9-]{1,63})+(?::\d{1,5})?(?:\/[^\s'"|);]*)?)['"]\s*\|\s*(?:irm|iwr|invoke-restmethod|invoke-webrequest)\b/gi;
  while ((m = barePipedFetcherRe.exec(text)) !== null) {
    add(m[1], true);
  }

  // 4. Strings reconstructed via deobfuscation (-f, concat, char arrays, reversals, inline base64)
  for (const s of resolvedStrings) {
    if (typeof s !== 'string') continue;
    const trimmed = s.trim();
    if (/^https?:\/\//i.test(trimmed)) {
      add(trimmed, true);
    } else if (/^[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?(?:\.[A-Za-z]{2,24})+(?::\d{1,5})?(?:\/[^\s]*)?$/.test(trimmed)) {
      add(trimmed, true);
    } else if (/^\d{1,3}(?:\.\d{1,3}){3}(?::\d{1,5})?(?:\/[^\s]*)?$/.test(trimmed)) {
      add(trimmed, true);
    }
  }

  return targets;
}

/**
 * Verify if a target URL strictly matches one of the configured official installer allowlist URLs.
 * Uses `new URL()` to resist userinfo (`@`) and prefix-domain spoofing.
 */
function isAllowlistedInstallerTarget(target, allowedUrls) {
  if (!target || !target.isFullUrl || !target.url) return false;
  if (target.url.protocol !== 'https:') return false;
  if (target.url.username || target.url.password) return false;

  const targetHost = target.url.hostname.toLowerCase();
  const targetPath = target.url.pathname;

  for (const rawAllowed of allowedUrls || []) {
    try {
      const allowed = new URL(rawAllowed);
      if (allowed.protocol !== 'https:') continue;
      if (allowed.hostname.toLowerCase() !== targetHost) continue;
      const allowedPath = allowed.pathname;
      if (allowedPath.endsWith('/')) {
        if (targetPath.startsWith(allowedPath)) return true;
      } else if (
        targetPath === allowedPath ||
        (allowedPath === '/' && (targetPath === '/' || targetPath === ''))
      ) {
        return true;
      }
    } catch {
      // Skip invalid config entry
    }
  }
  return false;
}

/**
 * Pattern sets for PowerShell & Windows command detection.
 */
const PS_FETCHER_RE =
  /\b(?:invoke-restmethod|irm|invoke-webrequest|iwr|start-bitstransfer|downloadstring|downloaddata|downloadfile|openread|getstringasync|getbytearrayasync|net\.webclient|system\.net\.webclient|net\.http\.httpclient|httpwebrequest|winhttp\.winhttprequest|msxml2\.(?:server)?xmlhttp|internetexplorer\.application)\b/i;

const PS_OR_SHELL_FETCHER_RE =
  /\b(?:invoke-restmethod|irm|invoke-webrequest|iwr|curl(?:\.exe)?|wget(?:\.exe)?|start-bitstransfer|downloadstring|downloaddata|downloadfile|openread|getstringasync|getbytearrayasync|net\.webclient|system\.net\.webclient)\b/i;

// Matches PowerShell dynamic execution sinks WITHOUT matching Elixir's `iex -S mix` or `iex(1)>`
const PS_EXEC_SINK_RE =
  /(?:\|\s*(?:[&.]\s*['"]?)?(?:iex|invoke-expression)\b|\b(?:invoke-expression)\b|\biex(?=\s*(?:[(|'"]|\$\(|\$\w|@\(|-c(?:ommand)?\b))|[&.]\s*['"](?:iex|invoke-expression)['"]|\[(?:system\.management\.automation\.)?scriptblock\]::create\b|invokecommand\.(?:invokescript|newscriptblock)\b|[&.]\s*\(\s*(?:gcm|gal|gci|get-command|get-alias|get-childitem|get-item|gi|dir|ls)\b[^)\r\n]{0,80}(?:iex|invoke-expression|alias:|\*e\*x\*|\*i\*e\*x\*|i\?x|\*x\*))/i;

// Direct syntactic cradle patterns: fetcher nested inside executor, or piped into executor
const PS_DIRECT_CRADLE_PATTERNS = [
  // iex (irm ...), iex(iwr ...), Invoke-Expression (New-Object Net.WebClient).DownloadString(...)
  /\b(?:iex|invoke-expression)\s*(?:\$|@)?\(\s*[^)\r\n]{0,400}?\b(?:irm|iwr|invoke-restmethod|invoke-webrequest|curl(?:\.exe)?|wget(?:\.exe)?|downloadstring|downloaddata|openread|getstringasync|webclient|webrequest|httpclient|xmlhttp|winhttp)\b/i,
  // & 'iex' (& 'irm' ...)  or  . 'iex' (irm ...)
  /[&.]\s*['"](?:iex|invoke-expression)['"]\s*(?:\$|@)?\(\s*[^)\r\n]{0,400}?\b(?:irm|iwr|invoke-restmethod|invoke-webrequest|curl(?:\.exe)?|wget(?:\.exe)?|downloadstring|webclient|webrequest|httpclient)\b/i,
  // (irm ...) | iex   or   irm ... | iex   or   (iwr ...).Content | iex   or   irm ... | % { iex $_ }
  /\b(?:irm|iwr|invoke-restmethod|invoke-webrequest|downloadstring|downloaddata|getstringasync|webclient|webrequest|httpclient)\b[^\r\n]{0,400}?\|\s*(?:(?:%|foreach(?:-object)?)\s*\{\s*)?(?:[&.]\s*['"]?)?(?:iex|invoke-expression)\b/i,
  // curl/wget piped to iex/Invoke-Expression (PowerShell aliases!)
  /\b(?:curl(?:\.exe)?|wget(?:\.exe)?)\b[^\r\n]{0,300}?\|\s*(?:(?:%|foreach(?:-object)?)\s*\{\s*)?(?:[&.]\s*['"]?)?(?:iex|invoke-expression)\b/i,
  // [scriptblock]::Create((irm ...))  or  InvokeCommand.InvokeScript((irm ...))
  /(?:\[(?:system\.management\.automation\.)?scriptblock\]::create|invokecommand\.(?:invokescript|newscriptblock))\s*\([^)\r\n]{0,400}?\b(?:irm|iwr|invoke-restmethod|invoke-webrequest|downloadstring|downloaddata|getstringasync|webclient|webrequest|httpclient|curl|wget)\b/i,
  // [Text.Encoding]::...GetString((iwr ...).Content) | iex  OR  iex ([Text.Encoding]::...((iwr ...)))
  /\b(?:iex|invoke-expression)\s*\([^)\r\n]{0,160}getstring\s*\([^)\r\n]{0,200}\b(?:irm|iwr|invoke-restmethod|invoke-webrequest|downloaddata|webclient)\b/i,
  // Dynamic call operator executing fetched text: & ([scriptblock]::Create((irm ...))) or & (irm ...)
  /[&.]\s*\(\s*(?:irm|iwr|invoke-restmethod|invoke-webrequest)\b/i,
  // Indirect variable cradle within same snippet: $x = irm ... ; iex $x  (or COM XMLHTTP responseText)
  /\$([A-Za-z_][A-Za-z0-9_]{0,24})\s*=\s*[^\r\n;]{0,120}\b(?:irm|iwr|invoke-restmethod|invoke-webrequest|downloadstring|downloaddata|getstringasync|webclient|webrequest|httpclient|xmlhttp|winhttp)\b[\s\S]{0,400}?(?:\b(?:iex|invoke-expression)\b[^\r\n;]{0,60}\$\1\b|\$\1\b[^\r\n;]{0,40}\|\s*(?:iex|invoke-expression)\b|\[(?:system\.management\.automation\.)?scriptblock\]::create\s*\(\s*\$\1\b|invokecommand\.(?:invokescript|newscriptblock)\s*\(\s*\$\1\b)/i,
  // Wildcard/alias cmdlet lookup paired with fetch: &(gcm *i*e*x*) (irm ...) or &(gi alias:iex) (irm ...)
  /[&.]\s*\(\s*(?:gcm|gal|gci|gi|dir|ls|get-command|get-alias|get-childitem|get-item)\b[^)\r\n]{0,60}\)\s*\([^)\r\n]{0,300}\b(?:irm|iwr|invoke-restmethod|invoke-webrequest|downloadstring|webclient)\b/i,
  /\b(?:irm|iwr|invoke-restmethod|invoke-webrequest|downloadstring|webclient)\b[^\r\n]{0,300}\|\s*[&.]\s*\(\s*(?:gcm|gal|gci|gi|dir|ls|get-command|get-alias|get-childitem|get-item)\b/i,
];

// Download-to-disk + execute / extract-and-execute
const PS_DOWNLOAD_TO_DISK_RE =
  /(?:\b(?:irm|iwr|invoke-restmethod|invoke-webrequest)\b[^\r\n]{0,240}(?:-outfile|-o\b|>|\|\s*(?:out-file|set-content|sc)\b)|\bdownloadfile\s*\(|\bstart-bitstransfer\b|\bcurl(?:\.exe)?\b[^\r\n]{0,240}(?:-o\b|-O\b|--output\b)|\bwget(?:\.exe)?\b[^\r\n]{0,240}(?:-O\b|--output-document\b))/i;

const PS_DISK_EXEC_RE =
  /(?:\b(?:start-process|saps|start|invoke-item|ii)\b|\b(?:cmd(?:\.exe)?\s+\/[ck]|(?:powershell|pwsh)(?:\.exe)?\s+[^\r\n]{0,80}(?:-(?:file|f)\b|\.(?:ps1|psm1)\b)|msiexec(?:\.exe)?|wscript(?:\.exe)?|cscript(?:\.exe)?|rundll32(?:\.exe)?)\b|\bexpand-archive\b[\s\S]{0,240}(?:start-process|saps|start\b|&|\.\s*\\|\.exe\b|\.ps1\b|\.bat\b|\.cmd\b)|(?:(?:^|[\r\n;&|])\s*(?:&|\.)?\s*['"]?(?:\$env:(?:temp|tmp|appdata|localappdata|public)|%temp%|%tmp%|%appdata%|%localappdata%|c:\\users\\public|\.[\\/])[^\r\n'"]{1,160}\.(?:exe|ps1|bat|cmd|vbs|js|msi|hta|scr|com|pif)\b))/im;

// Windows LOLBins remote download/execute cradles
const WINDOWS_LOLBIN_PATTERNS = [
  { name: 'mshta-remote', re: /\bmshta(?:\.exe)?\b[^\r\n]{0,200}(?:https?:\/\/|\\\\\d|javascript:|vbscript:|about:|\.[a-z]{2,10}\b\/)/i },
  { name: 'certutil-urlcache', re: /\bcertutil(?:\.exe)?\b[^\r\n]{0,160}(?:[-/]urlcache|[-/]verifyctl)[^\r\n]{0,160}(?:https?:\/\/|[-/]f\b|[-/]split\b)/i },
  { name: 'certutil-decode-exec', re: /\bcertutil(?:\.exe)?\b[^\r\n]{0,120}[-/]decode(?:hex)?\b[^\r\n]{0,200}(?:&&|;|\|)/i },
  { name: 'bitsadmin-transfer', re: /\bbitsadmin(?:\.exe)?\b[^\r\n]{0,160}\/(?:transfer|addfile)\b[^\r\n]{0,160}https?:\/\//i },
  { name: 'regsvr32-squiblydoo', re: /\bregsvr32(?:\.exe)?\b[^\r\n]{0,160}\/i\s*:\s*https?:\/\/[^\r\n]{0,160}scrobj\.dll/i },
  { name: 'rundll32-remote', re: /\brundll32(?:\.exe)?\b[^\r\n]{0,160}(?:javascript:|url\.dll|https?:\/\/|mshtml)/i },
  { name: 'msiexec-remote', re: /\bmsiexec(?:\.exe)?\b[^\r\n]{0,120}\/(?:i|q[nrb]*)\b[^\r\n]{0,120}https?:\/\//i },
  { name: 'conhost-headless', re: /\bconhost(?:\.exe)?\b[^\r\n]{0,80}--headless[^\r\n]{0,120}\b(?:powershell|pwsh|cmd|mshta|wscript|cscript|curl)\b/i },
  { name: 'wmic-process-create', re: /\bwmic(?:\.exe)?\b[^\r\n]{0,80}process\s+call\s+create[^\r\n]{0,160}\b(?:powershell|pwsh|cmd|mshta|certutil|bitsadmin)\b/i },
  { name: 'forfiles-powershell', re: /\bforfiles(?:\.exe)?\b[^\r\n]{0,120}\/c\s+[^\r\n]{0,120}\b(?:powershell|pwsh|mshta|cmd\s+\/c)\b/i },
];

// Unix/macOS pipe-to-shell (often bundled alongside PowerShell in cross-platform bot templates)
const UNIX_PIPE_TO_SHELL_RE =
  /\b(?:curl|wget)\b[^\r\n]{0,280}(?:https?:\/\/[^\s'"|;]+)\s*[^\r\n|]{0,80}\|\s*(?:sudo\s+)?(?:\/(?:usr\/)?bin\/)?(?:sh|bash|zsh|dash|ksh|pwsh|python3?|perl)\b/i;

const UNIX_BASE64_TO_SHELL_RE =
  /\bbase64\s+(?:-d|-D|--decode)\b[^\r\n]{0,80}\|\s*(?:sudo\s+)?(?:\/(?:usr\/)?bin\/)?(?:sh|bash|zsh|pwsh|python3?|perl)\b/i;

// Stealth, AV tampering, AMSI/ETW bypass, reflective loading
const PS_HIDDEN_WINDOW_RE =
  /(?:[-/](?:w(?:in(?:dow(?:style)?)?)?)\s+(?:h(?:idden)?|1)\b|\bWindowStyle\s+Hidden\b|\bCreateNoWindow\s*=\s*\$true\b|\bconhost(?:\.exe)?\s+--headless\b)/i;

const PS_DEFENDER_TAMPER_RE =
  /\b(?:(?:add|set)-mppreference\b[^\r\n]{0,180}(?:-exclusionpath|-exclusionprocess|-exclusionextension|-disablerealtimemonitoring|-disablebehaviormonitoring|-disableioavprotection|-disablescriptscanning)|sc(?:\.exe)?\s+(?:stop|config)\s+windefend)\b/i;

const PS_AMSI_ETW_BYPASS_RE =
  /\b(?:amsiutils|amsiinitfailed|amsicontext|amsiscanbuffer|etweventwrite)\b/i;

const PS_REFLECTION_MEMORY_EXEC_RE =
  /(?:\[(?:system\.)?reflection\.assembly\]::load\b|\bvirtualalloc\b[^\r\n]{0,200}\b(?:createthread|getdelegateforfunctionpointer|marshal::copy)\b)/i;

const PS_COMPRESSED_OR_XOR_EXEC_RE =
  /\bfrombase64string\b[\s\S]{0,300}(?:\b(?:gzipstream|deflatestream|memorystream)\b|-bxor\b)/i;

const PS_WILDCARD_CMDLET_RE =
  /[&.]\s*\(\s*(?:gcm|gal|gci|get-command|get-alias|get-childitem|get-item|gi|dir|ls)\b[^)\r\n]{0,80}(?:[*?]|alias:)[^)\r\n]{0,60}\)/i;

// ClickFix / Fake-Fix social engineering phrases
const CLICKFIX_PATTERNS = [
  /\b(?:win\s*\+\s*[rx]|windows\s*(?:key\s*)?\+\s*[rx])\b/i,
  /\bopen\s+(?:windows\s+)?powershell(?:\s*\([^)]*\)|\s+as\s+admin(?:istrator)?)?[^\r\n]{0,60}\b(?:paste|run|enter|execute)\b/i,
  /\b(?:paste\s+this|paste\s+(?:it|the\s+command)\s+and\s+(?:hit|press)\s+enter)\b/i,
  /\b(?:hit\s+this\s+exact\s+same\s+(?:error|issue|bug)|fixed\s+it\s+(?:completely\s+)?for\s+me|error\s+hasn't\s+come\s+back)\b/i,
];

const PASSWORD_ARCHIVE_RE =
  /(?:\.(?:zip|rar|7z)\b[\s\S]{0,200}\b(?:pass(?:word)?|pwd|archive\s+pass)\s*[:=]\s*['"]?[A-Za-z0-9!@#$%^&*_-]{3,32}|\b(?:pass(?:word)?|pwd)\s*[:=]\s*['"]?[A-Za-z0-9!@#$%^&*_-]{3,32}['"]?[\s\S]{0,200}\.(?:zip|rar|7z)\b)/i;

const CMD_KEYWORD_IN_STRING_RE =
  /\b(?:iex|irm|iwr|icm|invoke-expression|invoke-restmethod|invoke-webrequest|downloadstring|downloadfile|webclient|powershell|pwsh|mshta|certutil|http|https)\b/i;

const DOMAIN_LIKE_STRING_RE =
  /(?:https?:\/\/|^[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?(?:\.[A-Za-z]{2,12})+(?:\/[^\s]*)?$|^\d{1,3}(?:\.\d{1,3}){3})/;

/**
 * Evaluate a single deobfuscated text unit (either the main comment or a decoded payload)
 * and collect findings into `findingMap` (deduplicated by rule ID, keeping highest weight).
 */
function evaluateUnit(text, stats, opts, findingMap, allTargets, resolvedStrings) {
  const { config, hasGlobalObfuscation, sourceLabel } = opts;

  const addFinding = (id, weight, category, detail, evidence = '') => {
    const existing = findingMap.get(id);
    if (!existing || weight > existing.weight) {
      findingMap.set(id, {
        id,
        weight,
        category,
        detail,
        source: sourceLabel,
        evidence: evidence ? evidence.slice(0, 140) : '',
      });
    }
  };

  // Gather reconstructed strings from deobfuscation telemetry
  const localResolved = [
    ...stats.formatResolved.map((f) => f.resolved),
    ...stats.charArrayResolved,
    ...stats.arrayJoinResolved,
    ...stats.reversedStrings,
    ...stats.concatResolved,
    ...stats.replaceResolved,
    ...(stats.urlDecodedResolved || []),
    ...stats.inlineBase64Resolved,
    ...stats.envSlicingResolved,
  ];
  for (const s of localResolved) resolvedStrings.push(s);

  // Extract URLs & bare hostnames in fetch context
  const unitTargets = extractCommandTargets(text, localResolved);
  for (const t of unitTargets) allTargets.push(t);

  // Check allowlist eligibility for clean official installers
  const hasLocalObfuscation =
    hasGlobalObfuscation ||
    stats.formatResolved.length > 0 ||
    stats.backtickStuffingCount > 0 ||
    (stats.caretStuffingCount || 0) > 0 ||
    stats.charCodeCount > 0 ||
    stats.charArrayResolved.length > 0 ||
    stats.arrayJoinResolved.length > 0 ||
    stats.reversedStrings.length > 0 ||
    stats.concatResolved.length > 0 ||
    stats.replaceResolved.length > 0 ||
    (stats.urlDecodedResolved || []).length > 0 ||
    stats.inlineBase64Resolved.length > 0 ||
    stats.envVarSlicingCount > 0 ||
    stats.aliasesDefined.length > 0 ||
    stats.inlineBlockComments > 0;

  const hasDangerousSideEffects =
    PS_DEFENDER_TAMPER_RE.test(text) ||
    PS_AMSI_ETW_BYPASS_RE.test(text) ||
    PS_REFLECTION_MEMORY_EXEC_RE.test(text) ||
    PS_HIDDEN_WINDOW_RE.test(text);

  const allowlistCandidates = opts.inCodeBlock
    ? unitTargets
    : unitTargets.filter((t) => t.inFetchContext);

  const allTargetsAllowlisted =
    !hasLocalObfuscation &&
    !hasDangerousSideEffects &&
    allowlistCandidates.length > 0 &&
    allowlistCandidates.every((t) => isAllowlistedInstallerTarget(t, config.allowedInstallerUrls));

  // --- Category A: Critical Download & Execute Cradles ---

  // 1. Direct PowerShell download-and-execute cradle
  const matchedDirectCradle = PS_DIRECT_CRADLE_PATTERNS.find((re) => re.test(text));
  if (matchedDirectCradle) {
    if (!allTargetsAllowlisted) {
      const m = matchedDirectCradle.exec(text);
      addFinding(
        'ps-download-exec-cradle',
        95,
        'critical',
        'PowerShell remote download-and-execute cradle detected (in-memory payload execution)',
        m ? defangIndicator(m[0]) : '',
      );
    }
  } else if (
    opts.inCodeBlock &&
    PS_FETCHER_RE.test(text) &&
    PS_EXEC_SINK_RE.test(text) &&
    !allTargetsAllowlisted
  ) {
    // Co-occurrence of a PowerShell-specific fetcher and a PowerShell execution sink inside the same code block
    addFinding(
      'ps-download-exec-cradle',
      90,
      'critical',
      'PowerShell remote fetcher and dynamic execution sink combined in the same code block',
    );
  }

  // 2. Obfuscated URL/host passed to a PowerShell fetcher (even if `iex` is hidden/omitted!)
  const hasObfuscatedDomainOrUrl = localResolved.some(
    (s) => DOMAIN_LIKE_STRING_RE.test(s.trim()) && parseTarget(s) !== null,
  );
  if (hasObfuscatedDomainOrUrl && PS_OR_SHELL_FETCHER_RE.test(text)) {
    const sample = localResolved.find((s) => parseTarget(s) !== null) || '';
    addFinding(
      'ps-obfuscated-url-fetch',
      90,
      'critical',
      'Obfuscated domain or URL dynamically assembled for a download/fetch command',
      defangIndicator(sample),
    );
  }

  // 3. Obfuscated execution sink (obfuscation building cmdlet/payload + PS execution sink)
  const hasObfuscatedCmdlet = localResolved.some((s) => CMD_KEYWORD_IN_STRING_RE.test(s));
  if (
    PS_EXEC_SINK_RE.test(text) &&
    (hasObfuscatedCmdlet ||
      stats.backtickStuffingCount >= 2 ||
      stats.envVarSlicingCount > 0 ||
      stats.charArrayResolved.length > 0 ||
      stats.reversedStrings.length > 0 ||
      PS_WILDCARD_CMDLET_RE.test(text))
  ) {
    addFinding(
      'ps-obfuscated-execution',
      90,
      'critical',
      'Obfuscated PowerShell command combined with dynamic execution sink',
    );
  }

  // 4. Download-to-disk and execute (e.g. iwr -OutFile $env:TEMP\x.exe; start $env:TEMP\x.exe)
  if (PS_DOWNLOAD_TO_DISK_RE.test(text) && PS_DISK_EXEC_RE.test(text) && !allTargetsAllowlisted) {
    const mentionsTempDrop =
      /(?:\$env:(?:temp|tmp|appdata|localappdata|public)|%temp%|%tmp%|%appdata%|%localappdata%|c:\\users\\public)/i.test(
        text,
      );
    addFinding(
      'ps-download-to-disk-and-run',
      mentionsTempDrop ? 95 : 85,
      'critical',
      mentionsTempDrop
        ? 'Command downloads payload into temporary/AppData directory and executes it'
        : 'Command downloads remote file to disk and immediately executes it',
    );
  }

  // 5. Windows LOLBin remote download-and-execute cradles
  for (const lol of WINDOWS_LOLBIN_PATTERNS) {
    const lm = lol.re.exec(text);
    if (lm) {
      addFinding(
        `windows-lolbin-${lol.name}`,
        90,
        'critical',
        `Malicious Windows LOLBin execution pattern detected (${lol.name})`,
        defangIndicator(lm[0]),
      );
    }
  }

  // 6. Unix/macOS pipe-to-shell and base64-to-shell (common dual-OS bot spam)
  if (UNIX_PIPE_TO_SHELL_RE.test(text) && !allTargetsAllowlisted) {
    const um = UNIX_PIPE_TO_SHELL_RE.exec(text);
    addFinding(
      'unix-pipe-to-shell',
      80,
      'critical',
      'Unallowlisted remote script piped directly into a shell interpreter',
      um ? defangIndicator(um[0]) : '',
    );
  }
  if (UNIX_BASE64_TO_SHELL_RE.test(text)) {
    addFinding(
      'unix-base64-to-shell',
      90,
      'critical',
      'Base64-decoded payload piped directly into a shell interpreter',
    );
  }

  // --- Category B: Defense Evasion, Stealth Flags, AMSI/Defender/Memory Exec ---

  if (PS_AMSI_ETW_BYPASS_RE.test(text)) {
    addFinding(
      'ps-amsi-etw-bypass',
      95,
      'critical',
      'PowerShell AMSI/ETW security bypass technique detected',
    );
  }

  if (PS_DEFENDER_TAMPER_RE.test(text)) {
    addFinding(
      'ps-defender-tampering',
      85,
      'critical',
      'Windows Defender exclusion or real-time protection tampering command detected',
    );
  }

  if (PS_REFLECTION_MEMORY_EXEC_RE.test(text)) {
    addFinding(
      'ps-reflection-memory-exec',
      85,
      'critical',
      'In-memory .NET assembly loading or shellcode allocation pattern detected',
    );
  }

  if (PS_COMPRESSED_OR_XOR_EXEC_RE.test(text)) {
    addFinding(
      'ps-compressed-or-xor-payload',
      85,
      'critical',
      'Compressed or XOR-obfuscated Base64 PowerShell loader pattern detected',
    );
  }

  if (PS_HIDDEN_WINDOW_RE.test(text)) {
    addFinding(
      'ps-hidden-window',
      45,
      'evasion',
      'Hidden PowerShell/console window execution flag detected',
    );
  }

  // Count stacked PowerShell evasion flags on powershell/pwsh invocation
  if (/\b(?:powershell(?:\.exe)?|pwsh(?:\.exe)?)\b/i.test(text)) {
    let stealthFlags = 0;
    if (/(?:^|\s)[-/](?:nop(?:rofile)?)\b/i.test(text)) stealthFlags += 1;
    if (/(?:^|\s)[-/](?:noni(?:nteractive)?)\b/i.test(text)) stealthFlags += 1;
    if (/(?:^|\s)[-/](?:ep|exec(?:utionpolicy)?)\s+(?:bypass|unrestricted)\b/i.test(text)) stealthFlags += 1;
    if (/(?:^|\s)[-/](?:w(?:in(?:dow(?:style)?)?)?)\s+(?:h(?:idden)?|1)\b/i.test(text)) stealthFlags += 1;
    if (/(?:^|\s)[-/](?:nol(?:ogo)?)\b/i.test(text)) stealthFlags += 1;

    if (stealthFlags >= 3) {
      addFinding(
        'ps-stealth-flag-combo',
        60,
        'evasion',
        `PowerShell launched with ${stealthFlags} stacked stealth/bypass flags`,
      );
    } else if (stealthFlags === 2) {
      addFinding(
        'ps-stealth-flag-combo',
        35,
        'evasion',
        'PowerShell launched with multiple stealth/bypass flags',
      );
    }
  }

  // --- Category C: Static Obfuscation Signals ---

  if (stats.formatResolved.length > 0) {
    const suspiciousFmt = stats.formatResolved.find(
      (f) => DOMAIN_LIKE_STRING_RE.test(f.resolved.trim()) || CMD_KEYWORD_IN_STRING_RE.test(f.resolved),
    );
    if (suspiciousFmt) {
      addFinding(
        'obf-format-operator-assembly',
        55,
        'obfuscation',
        'PowerShell -f format operator used to assemble domain, URL, or command keyword',
        defangIndicator(suspiciousFmt.resolved),
      );
    }
  }

  if (stats.backtickStuffingCount >= 2) {
    addFinding(
      'obf-backtick-stuffing',
      50,
      'obfuscation',
      `PowerShell intra-token backtick obfuscation detected (${stats.backtickStuffingCount} ticks)`,
    );
  }

  if ((stats.caretStuffingCount || 0) >= 2) {
    addFinding(
      'obf-cmd-caret-stuffing',
      55,
      'obfuscation',
      `CMD caret (^) token obfuscation detected (${stats.caretStuffingCount} carets)`,
    );
  }

  if (stats.envVarSlicingCount > 0) {
    addFinding(
      'obf-env-var-slicing',
      70,
      'obfuscation',
      'Environment or built-in variable character slicing (Invoke-Obfuscation technique)',
    );
  }

  if (PS_WILDCARD_CMDLET_RE.test(text)) {
    addFinding(
      'obf-wildcard-cmdlet-invocation',
      65,
      'obfuscation',
      'Dynamic cmdlet execution via wildcard alias/command lookup',
    );
  }

  if (stats.charArrayResolved.length > 0 || stats.charCodeCount >= 3) {
    const suspiciousChar =
      stats.charArrayResolved.some(
        (s) => DOMAIN_LIKE_STRING_RE.test(s.trim()) || CMD_KEYWORD_IN_STRING_RE.test(s),
      ) || hasObfuscatedCmdlet;
    addFinding(
      'obf-char-array-construction',
      suspiciousChar ? 60 : 35,
      'obfuscation',
      'Character-code / byte-array string construction used to hide command or target',
    );
  }

  if (stats.reversedStrings.length > 0) {
    const suspiciousRev = stats.reversedStrings.some(
      (s) => DOMAIN_LIKE_STRING_RE.test(s.trim()) || CMD_KEYWORD_IN_STRING_RE.test(s),
    );
    if (suspiciousRev) {
      addFinding(
        'obf-string-reversal',
        55,
        'obfuscation',
        'Reversed string decoded into a command keyword or network target',
      );
    }
  }

  if (stats.aliasesDefined.some((a) => /^(?:iex|invoke-expression|irm|invoke-restmethod|iwr|invoke-webrequest|icm|invoke-command)$/i.test(a.target))) {
    addFinding(
      'obf-alias-redirection',
      45,
      'obfuscation',
      'Custom PowerShell alias created for high-risk execution or web-fetch cmdlet',
    );
  }

  if (
    stats.concatResolved.some(
      (s) =>
        (DOMAIN_LIKE_STRING_RE.test(s.trim()) && parseTarget(s) !== null) ||
        CMD_KEYWORD_IN_STRING_RE.test(s),
    ) &&
    (PS_OR_SHELL_FETCHER_RE.test(text) || PS_EXEC_SINK_RE.test(text))
  ) {
    addFinding(
      'obf-string-concat-command',
      45,
      'obfuscation',
      'String concatenation used to hide URL, domain, or PowerShell cmdlet',
    );
  }

  if (
    stats.replaceResolved.some(
      (s) => DOMAIN_LIKE_STRING_RE.test(s.trim()) || CMD_KEYWORD_IN_STRING_RE.test(s),
    )
  ) {
    addFinding(
      'obf-string-replace-command',
      45,
      'obfuscation',
      'String replacement used to reconstruct URL, domain, or PowerShell cmdlet',
    );
  }
}

/**
 * Evaluate recursively decoded Base64 / GZip / Deflate / XOR / Hex payloads.
 */
function evaluateDecodedPayloads(decodedPayloads, opts, findingMap, allTargets, resolvedStrings) {
  for (const item of decodedPayloads || []) {
    if (item.source === 'encoded-command') {
      if (!item.decoded || item.decoded.length === 0) {
        // Opaque / binary / unreadable PowerShell -EncodedCommand blob
        findingMap.set('ps-encoded-command-opaque', {
          id: 'ps-encoded-command-opaque',
          weight: 85,
          category: 'critical',
          detail: 'PowerShell -EncodedCommand with opaque/non-printable Base64 payload',
          source: 'encoded-command',
          evidence: `base64 (${item.rawLength} chars)`,
        });
        continue;
      }

      // Inspect decoded payload(s) in an isolated sub-map to check if benign or malicious!
      let decodedSuspicious = false;
      for (const dec of item.decoded) {
        const subMap = new Map();
        evaluateUnit(
          dec.deobfuscatedText,
          dec.stats,
          { ...opts, inCodeBlock: true, sourceLabel: `decoded:${dec.encoding}` },
          subMap,
          allTargets,
          resolvedStrings,
        );
        if (dec.nestedPayloads && dec.nestedPayloads.length > 0) {
          evaluateDecodedPayloads(dec.nestedPayloads, opts, subMap, allTargets, resolvedStrings);
        }

        // Check if decoded text has any network/exec/shell/stealth/obfuscation indicator
        const decodedHasRisk =
          subMap.size > 0 ||
          PS_OR_SHELL_FETCHER_RE.test(dec.deobfuscatedText) ||
          PS_EXEC_SINK_RE.test(dec.deobfuscatedText) ||
          /https?:\/\//i.test(dec.deobfuscatedText) ||
          /\b(?:start-process|saps|cmd\.exe|powershell|pwsh|mshta|certutil|net\s+user|reg\s+add|schtasks)\b/i.test(
            dec.deobfuscatedText,
          );

        if (decodedHasRisk) {
          decodedSuspicious = true;
          for (const [k, v] of subMap.entries()) {
            const existing = findingMap.get(k);
            if (!existing || v.weight > existing.weight) findingMap.set(k, v);
          }
        }
      }

      if (decodedSuspicious) {
        findingMap.set('ps-encoded-command-malicious', {
          id: 'ps-encoded-command-malicious',
          weight: 100,
          category: 'critical',
          detail: 'PowerShell -EncodedCommand decodes to malicious/network/execution instructions',
          source: 'encoded-command',
          evidence: defangIndicator(item.decoded[0].deobfuscatedText.slice(0, 120)),
        });
      } else {
        // Benign-looking decoded payload (e.g. `Write-Host "Hello"` in a CLI bug report):
        // gently flag instead of auto-hiding/deleting!
        findingMap.set('ps-encoded-command-review', {
          id: 'ps-encoded-command-review',
          weight: 40,
          category: 'advisory',
          detail: 'PowerShell -EncodedCommand detected (decoded content appears benign; flagged for review)',
          source: 'encoded-command',
          evidence: item.decoded[0].deobfuscatedText.slice(0, 100),
        });
      }
    } else {
      // FromBase64String / shell-base64 / FromHexString
      for (const dec of item.decoded || []) {
        evaluateUnit(
          dec.deobfuscatedText,
          dec.stats,
          { ...opts, inCodeBlock: true, sourceLabel: `decoded:${dec.encoding}` },
          findingMap,
          allTargets,
          resolvedStrings,
        );
        if (dec.nestedPayloads && dec.nestedPayloads.length > 0) {
          evaluateDecodedPayloads(dec.nestedPayloads, opts, findingMap, allTargets, resolvedStrings);
        }
      }
    }
  }
}

/**
 * Determine recommended moderation action from score, config, and event type.
 */
function resolveAction(score, config) {
  const mode = config.actionMode || 'hide';
  const { flag = 40, hide = 70, delete: del = 90 } = config.thresholds || {};

  if (score < flag) return 'allow';
  if (mode === 'dry-run') return score >= hide ? 'dry-run-moderate' : 'dry-run-flag';
  if (mode === 'flag-only') return 'flag';
  if (mode === 'delete') return score >= hide ? 'delete' : 'flag';
  if (mode === 'tiered') {
    if (score >= del) return 'delete';
    if (score >= hide) return 'hide';
    return 'flag';
  }
  // Default: 'hide'
  return score >= hide ? 'hide' : 'flag';
}

/**
 * Main entry point: analyze a GitHub comment (or issue/review body) and return
 * a structured moderation verdict.
 */
export function analyzeComment(body, options = {}) {
  const config = options.config || loadConfig();
  const metadata = options.metadata || {};

  // 1. Author trust bypass checks
  const authorLogin = (metadata.authorLogin || '').toLowerCase();
  const authorAssociation = (metadata.authorAssociation || '').toUpperCase();
  const skipAssociations = new Set((config.trust?.skipAuthorAssociations || []).map((s) => s.toUpperCase()));
  const skipUsers = new Set((config.trust?.skipUsers || []).map((s) => s.toLowerCase()));

  if (
    !options.ignoreTrust &&
    ((authorAssociation && skipAssociations.has(authorAssociation)) ||
      (authorLogin && skipUsers.has(authorLogin)))
  ) {
    return {
      action: 'allow',
      skippedReason: 'trusted-author',
      score: 0,
      rawScore: 0,
      findings: [],
      defangedIndicators: [],
      deobfuscatedPreview: '',
    };
  }

  // No exception for text that contains our own notice marker: anyone can paste it.
  // The bot's own comments are skipped by author (trust.skipUsers).

  // 2. Normalization pass (Unicode, NFKC, homoglyphs, smart quotes/dashes, invisible chars, HTML)
  const norm = normalizeComment(body, config.limits);
  const findingMap = new Map();
  const allTargets = [];
  const resolvedStrings = [];

  const hasGlobalObfuscation =
    norm.evasionStats.invisibleInCommandCtx > 0 ||
    norm.evasionStats.bidiOverrideCount > 0 ||
    norm.evasionStats.mixedScriptTokens.length > 0 ||
    norm.evasionStats.htmlCommentSplits > 0;

  // Record Unicode / HTML evasion findings (weighted higher when paired with commands)
  if (norm.evasionStats.bidiOverrideCount > 0) {
    findingMap.set('obf-bidi-override', {
      id: 'obf-bidi-override',
      weight: 60,
      category: 'obfuscation',
      detail: `Unicode BiDi override characters detected (${norm.evasionStats.bidiOverrideCount})`,
      source: 'normalizer',
      evidence: '',
    });
  }
  if (norm.evasionStats.invisibleInCommandCtx > 0) {
    findingMap.set('obf-invisible-chars', {
      id: 'obf-invisible-chars',
      weight: norm.evasionStats.invisibleInCommandCtx >= 3 ? 55 : 35,
      category: 'obfuscation',
      detail: `Invisible/zero-width characters embedded inside ASCII tokens (${norm.evasionStats.invisibleInCommandCtx})`,
      source: 'normalizer',
      evidence: '',
    });
  }
  if (norm.evasionStats.mixedScriptTokens.length > 0) {
    findingMap.set('obf-homoglyph-spoofing', {
      id: 'obf-homoglyph-spoofing',
      weight: 60,
      category: 'obfuscation',
      detail: 'Mixed-script / Cyrillic-Greek homoglyph spoofing inside ASCII command tokens',
      source: 'normalizer',
      evidence: norm.evasionStats.mixedScriptTokens
        .slice(0, 4)
        .map((t) => t.folded)
        .join(', '),
    });
  }
  if (norm.evasionStats.htmlCommentSplits > 0) {
    findingMap.set('obf-html-comment-splitting', {
      id: 'obf-html-comment-splitting',
      weight: 55,
      category: 'obfuscation',
      detail: `HTML comments splitting alphanumeric tokens (${norm.evasionStats.htmlCommentSplits})`,
      source: 'normalizer',
      evidence: '',
    });
  }

  // 3. Deobfuscate & evaluate full normalized text, markdown-stripped text, and each code segment
  const mainDeob = deobfuscatePowerShell(norm.normalized, {
    ...config.limits,
    inCodeBlock: false,
  });

  evaluateUnit(
    mainDeob.text,
    mainDeob.stats,
    { config, hasGlobalObfuscation, inCodeBlock: false, sourceLabel: 'comment-body' },
    findingMap,
    allTargets,
    resolvedStrings,
  );
  evaluateDecodedPayloads(
    mainDeob.decodedPayloads,
    { config, hasGlobalObfuscation, inCodeBlock: true },
    findingMap,
    allTargets,
    resolvedStrings,
  );

  // If HTML comments/entities or inline markdown formatting changed the text, analyze that view too!
  if (norm.markdownStripped !== norm.normalized) {
    const mdDeob = deobfuscatePowerShell(norm.markdownStripped, {
      ...config.limits,
      inCodeBlock: false,
    });
    evaluateUnit(
      mdDeob.text,
      mdDeob.stats,
      { config, hasGlobalObfuscation, inCodeBlock: false, sourceLabel: 'markdown-stripped' },
      findingMap,
      allTargets,
      resolvedStrings,
    );
    evaluateDecodedPayloads(
      mdDeob.decodedPayloads,
      { config, hasGlobalObfuscation, inCodeBlock: true },
      findingMap,
      allTargets,
      resolvedStrings,
    );
  }

  // Evaluate each fenced code block with `inCodeBlock: true` (catches leading backticks & multi-line cradles!)
  for (let idx = 0; idx < norm.strippedCodeSegments.fenced.length; idx++) {
    const block = norm.strippedCodeSegments.fenced[idx];
    const blockDeob = deobfuscatePowerShell(block.code, {
      ...config.limits,
      inCodeBlock: true,
    });
    evaluateUnit(
      blockDeob.text,
      blockDeob.stats,
      { config, hasGlobalObfuscation, inCodeBlock: true, sourceLabel: `code-block#${idx + 1}` },
      findingMap,
      allTargets,
      resolvedStrings,
    );
    evaluateDecodedPayloads(
      blockDeob.decodedPayloads,
      { config, hasGlobalObfuscation, inCodeBlock: true },
      findingMap,
      allTargets,
      resolvedStrings,
    );
  }

  // Evaluate inline code spans (e.g. ``iex (irm ("win{0}it.s{1}s" -f "in","b"))``)
  for (let idx = 0; idx < norm.strippedCodeSegments.inline.length; idx++) {
    const span = norm.strippedCodeSegments.inline[idx];
    const spanDeob = deobfuscatePowerShell(span, {
      ...config.limits,
      inCodeBlock: true,
    });
    evaluateUnit(
      spanDeob.text,
      spanDeob.stats,
      { config, hasGlobalObfuscation, inCodeBlock: true, sourceLabel: `inline-code#${idx + 1}` },
      findingMap,
      allTargets,
      resolvedStrings,
    );
    evaluateDecodedPayloads(
      spanDeob.decodedPayloads,
      { config, hasGlobalObfuscation, inCodeBlock: true },
      findingMap,
      allTargets,
      resolvedStrings,
    );
  }

  // --- Category D: Infrastructure & Social Engineering Amplifiers ---
  const blockedDomains = new Set((config.blockedDomains || []).map((d) => d.toLowerCase()));
  const highRiskTlds = new Set((config.highRiskTlds || []).map((t) => t.toLowerCase()));
  const shortenerHosts = new Set((config.urlShortenersAndPasteHosts || []).map((h) => h.toLowerCase()));

  const uniqueHosts = new Map();
  for (const t of allTargets) {
    const existing = uniqueHosts.get(t.host);
    if (!existing || (!existing.inFetchContext && t.inFetchContext)) {
      uniqueHosts.set(t.host, t);
    }
  }

  for (const target of uniqueHosts.values()) {
    const host = target.host;
    // Check known bad campaign domains (exact or subdomain)
    const isBlocked =
      blockedDomains.has(host) ||
      [...blockedDomains].some((bd) => host.endsWith(`.${bd}`));
    if (isBlocked) {
      findingMap.set('infra-known-bad-domain', {
        id: 'infra-known-bad-domain',
        weight: 95,
        category: 'infrastructure',
        detail: 'Known malicious campaign domain matched blocklist',
        source: 'infrastructure',
        evidence: defangIndicator(target.raw),
      });
    }

    // Score high-risk infrastructure ONLY when target appears inside a fetch/command context
    if (target.inFetchContext) {
      if (isPublicIpv4(host)) {
        findingMap.set('infra-raw-ip-url', {
          id: 'infra-raw-ip-url',
          weight: 30,
          category: 'infrastructure',
          detail: 'Command fetches content directly from a public IPv4 address',
          source: 'infrastructure',
          evidence: defangIndicator(target.raw),
        });
      }
      if (highRiskTlds.has(target.tld)) {
        findingMap.set('infra-high-risk-tld', {
          id: 'infra-high-risk-tld',
          weight: 25,
          category: 'infrastructure',
          detail: `Command targets high-abuse TLD (.${target.tld})`,
          source: 'infrastructure',
          evidence: defangIndicator(target.raw),
        });
      }
      if (
        shortenerHosts.has(host) ||
        [...shortenerHosts].some((sh) => host.endsWith(`.${sh}`))
      ) {
        findingMap.set('infra-shortener-or-paste', {
          id: 'infra-shortener-or-paste',
          weight: 35,
          category: 'infrastructure',
          detail: 'Command fetches payload via URL shortener or raw paste/file-drop host',
          source: 'infrastructure',
          evidence: defangIndicator(target.raw),
        });
      }
    }
  }

  // ClickFix / Fake-Fix social engineering amplifier
  let clickfixHits = 0;
  for (const re of CLICKFIX_PATTERNS) {
    if (re.test(norm.normalized)) clickfixHits += 1;
  }
  const hasAnyCommandSignal =
    findingMap.size > 0 ||
    PS_OR_SHELL_FETCHER_RE.test(mainDeob.text) ||
    /\b(?:powershell|pwsh|cmd(?:\.exe)?|mshta)\b/i.test(mainDeob.text);

  if (clickfixHits > 0 && hasAnyCommandSignal) {
    findingMap.set('social-clickfix-lure', {
      id: 'social-clickfix-lure',
      weight: clickfixHits >= 2 ? 25 : 15,
      category: 'social-engineering',
      detail: 'ClickFix / fake-fix social engineering phrasing paired with terminal command',
      source: 'comment-body',
      evidence: '',
    });
  }

  // Password-protected archive lure (often paired with external download URL)
  if (PASSWORD_ARCHIVE_RE.test(norm.normalized) && uniqueHosts.size > 0) {
    findingMap.set('social-password-protected-archive', {
      id: 'social-password-protected-archive',
      weight: 45,
      category: 'social-engineering',
      detail: 'Comment distributes a password-protected archive link (common malware evasion lure)',
      source: 'comment-body',
      evidence: '',
    });
  }

  // 4. Compute score before account-age bonus
  let rawScore = 0;
  for (const f of findingMap.values()) {
    rawScore += f.weight;
  }

  // Optional account-age heuristic bonus (ONLY amplifies existing suspicious signals!)
  const acctCfg = config.accountHeuristics || {};
  if (
    acctCfg.enabled &&
    rawScore >= (acctCfg.minBaseScoreForBonus ?? 30) &&
    metadata.authorCreatedAt
  ) {
    const createdMs = Date.parse(metadata.authorCreatedAt);
    if (Number.isFinite(createdMs)) {
      const ageDays = (Date.now() - createdMs) / (1000 * 60 * 60 * 24);
      if (ageDays <= (acctCfg.newAccountDays ?? 14) && (!authorAssociation || authorAssociation === 'NONE')) {
        const bonus = acctCfg.newAccountBonus ?? 10;
        findingMap.set('acct-new-unaffiliated-author', {
          id: 'acct-new-unaffiliated-author',
          weight: bonus,
          category: 'account',
          detail: `Unaffiliated account created ${Math.max(0, Math.floor(ageDays))} day(s) ago`,
          source: 'metadata',
          evidence: '',
        });
        rawScore += bonus;
      }
    }
  }

  const score = Math.min(100, rawScore);
  const action = resolveAction(score, config);

  const findings = [...findingMap.values()].sort((a, b) => b.weight - a.weight);
  const defangedIndicators = [...uniqueHosts.values()].map((t) => defangIndicator(t.raw));

  return {
    action,
    skippedReason: null,
    score,
    rawScore,
    findings,
    defangedIndicators,
    deobfuscatedPreview: mainDeob.text.slice(0, 600),
    evasionStats: norm.evasionStats,
  };
}
