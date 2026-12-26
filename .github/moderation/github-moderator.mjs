/**
 * GitHub Actions moderation entrypoint for comment, review, discussion, and issue events.
 *
 * Security properties:
 *  - Reads event payload directly from $GITHUB_EVENT_PATH (zero shell interpolation of untrusted text).
 *  - Uses native Node.js fetch (zero third-party runtime dependencies).
 *  - Supports hide (GraphQL minimizeComment), delete, tiered, flag-only, and dry-run modes.
 *  - Writes sanitized, defanged forensic summaries to $GITHUB_STEP_SUMMARY.
 */

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { analyzeComment, loadConfig } from './analyzer.mjs';

const GITHUB_API_BASE = process.env.GITHUB_API_URL || 'https://api.github.com';
const GITHUB_GRAPHQL_URL = process.env.GITHUB_GRAPHQL_URL || 'https://api.github.com/graphql';

/**
 * Normalize supported GitHub webhook payloads into a single moderation target descriptor.
 */
export function extractTargetFromEvent(eventName, payload) {
  if (!payload || typeof payload !== 'object') return null;

  const repoFull = payload.repository?.full_name || '';
  const [owner = '', repo = ''] = repoFull.split('/');

  switch (eventName) {
    case 'issue_comment': {
      const c = payload.comment;
      if (!c) return null;
      return {
        eventName,
        kind: 'issue_comment',
        owner,
        repo,
        body: c.body || '',
        nodeId: c.node_id || '',
        numericId: c.id,
        issueNumber: payload.issue?.number ?? null,
        htmlUrl: c.html_url || '',
        authorLogin: c.user?.login || '',
        authorAssociation: c.author_association || '',
      };
    }
    case 'pull_request_review_comment': {
      const c = payload.comment;
      if (!c) return null;
      return {
        eventName,
        kind: 'pull_request_review_comment',
        owner,
        repo,
        body: c.body || '',
        nodeId: c.node_id || '',
        numericId: c.id,
        issueNumber: payload.pull_request?.number ?? null,
        htmlUrl: c.html_url || '',
        authorLogin: c.user?.login || '',
        authorAssociation: c.author_association || '',
      };
    }
    case 'pull_request_review': {
      const r = payload.review;
      if (!r || !r.body) return null;
      return {
        eventName,
        kind: 'pull_request_review',
        owner,
        repo,
        body: r.body || '',
        nodeId: r.node_id || '',
        numericId: r.id,
        issueNumber: payload.pull_request?.number ?? null,
        htmlUrl: r.html_url || '',
        authorLogin: r.user?.login || '',
        authorAssociation: r.author_association || '',
      };
    }
    case 'discussion_comment': {
      const c = payload.comment;
      if (!c) return null;
      return {
        eventName,
        kind: 'discussion_comment',
        owner,
        repo,
        body: c.body || '',
        nodeId: c.node_id || '',
        numericId: c.id,
        issueNumber: payload.discussion?.number ?? null,
        htmlUrl: c.html_url || '',
        authorLogin: c.user?.login || '',
        authorAssociation: c.author_association || '',
      };
    }
    case 'issues': {
      const issue = payload.issue;
      if (!issue) return null;
      return {
        eventName,
        kind: 'issue',
        owner,
        repo,
        body: `${issue.title || ''}\n\n${issue.body || ''}`,
        nodeId: issue.node_id || '',
        numericId: issue.id,
        issueNumber: issue.number,
        htmlUrl: issue.html_url || '',
        authorLogin: issue.user?.login || '',
        authorAssociation: issue.author_association || '',
        labels: (issue.labels || []).map((l) => l.name),
      };
    }
    case 'workflow_dispatch': {
      const sampleText = payload.inputs?.sample_text || '';
      return {
        eventName,
        kind: 'manual_test',
        owner,
        repo,
        body: sampleText,
        nodeId: '',
        numericId: null,
        issueNumber: null,
        htmlUrl: '',
        authorLogin: payload.sender?.login || 'manual-test',
        authorAssociation: 'NONE',
      };
    }
    default:
      return null;
  }
}

/**
 * Thin GitHub REST/GraphQL API client with injectable `fetchImpl` for unit testing.
 */
export function createGitHubClient(token, fetchImpl = globalThis.fetch) {
  const headers = {
    Accept: 'application/vnd.github+json',
    'X-GitHub-Api-Version': '2022-11-28',
    'User-Agent': 'github-powershell-comment-moderation/1.0',
    ...(token ? { Authorization: `Bearer ${token}` } : {}),
  };

  async function rest(method, apiPath, body) {
    const url = `${GITHUB_API_BASE}${apiPath}`;
    const res = await fetchImpl(url, {
      method,
      headers: body !== undefined ? { ...headers, 'Content-Type': 'application/json' } : headers,
      body: body !== undefined ? JSON.stringify(body) : undefined,
    });
    if (!res.ok) {
      const text = await res.text().catch(() => '');
      throw new Error(`GitHub REST ${method} ${apiPath} failed (${res.status}): ${text.slice(0, 300)}`);
    }
    if (res.status === 204) return null;
    const text = await res.text().catch(() => '');
    return text ? JSON.parse(text) : null;
  }

  async function graphql(query, variables) {
    const res = await fetchImpl(GITHUB_GRAPHQL_URL, {
      method: 'POST',
      headers: { ...headers, 'Content-Type': 'application/json' },
      body: JSON.stringify({ query, variables }),
    });
    if (!res.ok) {
      const text = await res.text().catch(() => '');
      throw new Error(`GitHub GraphQL request failed (${res.status}): ${text.slice(0, 300)}`);
    }
    const json = await res.json();
    if (Array.isArray(json.errors) && json.errors.length > 0) {
      throw new Error(`GitHub GraphQL errors: ${json.errors.map((e) => e.message).join('; ')}`);
    }
    return json.data;
  }

  return {
    async getUser(login) {
      if (!login) return null;
      return rest('GET', `/users/${encodeURIComponent(login)}`);
    },

    async minimizeComment(nodeId, classifier = 'ABUSE') {
      const mutation = `
        mutation MinimizeMaliciousComment($subjectId: ID!, $classifier: ReportedContentClassifiers!) {
          minimizeComment(input: { subjectId: $subjectId, classifier: $classifier }) {
            minimizedComment {
              isMinimized
              minimizedReason
            }
          }
        }
      `;
      return graphql(mutation, { subjectId: nodeId, classifier });
    },

    async isMinimized(nodeId) {
      const data = await graphql(
        'query($id: ID!) { node(id: $id) { ... on Minimizable { isMinimized } } }',
        { id: nodeId },
      );
      return Boolean(data?.node?.isMinimized);
    },

    async deleteIssueComment(owner, repo, commentId) {
      return rest('DELETE', `/repos/${owner}/${repo}/issues/comments/${commentId}`);
    },

    async deletePullReviewComment(owner, repo, commentId) {
      return rest('DELETE', `/repos/${owner}/${repo}/pulls/comments/${commentId}`);
    },

    async deleteDiscussionComment(nodeId) {
      const mutation = `
        mutation DeleteMaliciousDiscussionComment($id: ID!) {
          deleteDiscussionComment(input: { id: $id }) {
            comment { id }
          }
        }
      `;
      return graphql(mutation, { id: nodeId });
    },

    async closeIssueAsSpam(owner, repo, issueNumber) {
      return rest('PATCH', `/repos/${owner}/${repo}/issues/${issueNumber}`, {
        state: 'closed',
        state_reason: 'not_planned',
      });
    },

    async lockIssue(owner, repo, issueNumber, lockReason = 'spam') {
      return rest('PUT', `/repos/${owner}/${repo}/issues/${issueNumber}/lock`, {
        lock_reason: lockReason,
      });
    },

    async addLabels(owner, repo, issueNumber, labels) {
      return rest('POST', `/repos/${owner}/${repo}/issues/${issueNumber}/labels`, {
        labels,
      });
    },

    async createIssueComment(owner, repo, issueNumber, body) {
      return rest('POST', `/repos/${owner}/${repo}/issues/${issueNumber}/comments`, {
        body,
      });
    },
  };
}

/**
 * Execute the appropriate GitHub moderation API action for the evaluated target.
 */
async function executeModerationAction(target, verdict, config, client) {
  const executed = [];

  if (
    target.kind === 'manual_test' ||
    verdict.action === 'allow' ||
    verdict.action === 'flag' ||
    verdict.action === 'dry-run-flag' ||
    verdict.action === 'dry-run-moderate'
  ) {
    return executed;
  }

  const classifier = config.minimizeClassifier || 'ABUSE';

  if (target.kind === 'issue') {
    const issuePol = config.issuesPolicy || {};
    if (!issuePol.moderateIssues) {
      return ['issue-moderation-disabled'];
    }
    // Every later edit runs this again: act and warn once
    if (issuePol.addLabel && target.labels?.includes(issuePol.addLabel)) {
      return ['already-moderated'];
    }
    if (issuePol.addLabel && target.issueNumber) {
      try {
        await client.addLabels(target.owner, target.repo, target.issueNumber, [issuePol.addLabel]);
        executed.push(`label:${issuePol.addLabel}`);
      } catch (err) {
        executed.push(`label-failed:${err.message}`);
      }
    }
    const closeScore = issuePol.closeMinScore ?? 0;
    if (issuePol.closeAsNotPlanned && target.issueNumber && verdict.score >= closeScore) {
      await client.closeIssueAsSpam(target.owner, target.repo, target.issueNumber);
      executed.push('close-issue:not_planned');
    }
    if (issuePol.lockReason && target.issueNumber) {
      await client.lockIssue(target.owner, target.repo, target.issueNumber, issuePol.lockReason);
      executed.push(`lock-issue:${issuePol.lockReason}`);
    } else if (config.postWarningReply && issuePol.warningReplyTemplate && target.issueNumber) {
      await client.createIssueComment(
        target.owner,
        target.repo,
        target.issueNumber,
        issuePol.warningReplyTemplate,
      );
      executed.push('post-warning-reply');
    }
    return executed;
  }

  if (verdict.action === 'delete') {
    if (target.kind === 'issue_comment') {
      try {
        await client.deleteIssueComment(target.owner, target.repo, target.numericId);
      } catch (err) {
        // Someone else already removed it
        if (/failed \(404\)/.test(err.message)) return ['already-gone'];
        throw err;
      }
      executed.push('delete-issue-comment');
    } else if (target.kind === 'pull_request_review_comment') {
      await client.deletePullReviewComment(target.owner, target.repo, target.numericId);
      executed.push('delete-pr-review-comment');
    } else if (target.kind === 'discussion_comment') {
      await client.deleteDiscussionComment(target.nodeId);
      executed.push('delete-discussion-comment');
    } else if (target.kind === 'pull_request_review') {
      // GitHub API does not support deleting submitted PR reviews; minimize instead.
      await client.minimizeComment(target.nodeId, classifier);
      executed.push(`minimize-review:${classifier}`);
    }
  } else if (verdict.action === 'hide') {
    if (target.edited && (await client.isMinimized(target.nodeId))) return ['already-hidden'];
    await client.minimizeComment(target.nodeId, classifier);
    executed.push(`minimize:${classifier}`);
  }

  // Optional thread warning reply (only on issue/PR comments, never on locked issues)
  if (
    config.postWarningReply &&
    config.warningReplyTemplate &&
    target.kind === 'issue_comment' &&
    target.issueNumber
  ) {
    await client.createIssueComment(
      target.owner,
      target.repo,
      target.issueNumber,
      config.warningReplyTemplate,
    );
    executed.push('post-warning-reply');
  }

  return executed;
}

function parseListEnv(value) {
  if (!value || typeof value !== 'string') return [];
  return value
    .split(/[\r\n,]+/)
    .map((s) => s.trim())
    .filter(Boolean);
}

/**
 * Apply optional action/environment overrides on top of a loaded config object.
 */
export function applyEnvConfigOverrides(config, env = process.env) {
  const next = {
    ...config,
    allowedInstallerUrls: [...(config.allowedInstallerUrls || [])],
    blockedDomains: [...(config.blockedDomains || [])],
  };

  if (env.MODERATION_ACTION_MODE) {
    next.actionMode = env.MODERATION_ACTION_MODE.trim();
  }
  const extraAllowed = parseListEnv(env.MODERATION_EXTRA_ALLOWED_URLS);
  if (extraAllowed.length > 0) {
    next.allowedInstallerUrls.push(...extraAllowed);
  }
  const extraBlocked = parseListEnv(env.MODERATION_EXTRA_BLOCKED_DOMAINS);
  if (extraBlocked.length > 0) {
    next.blockedDomains.push(...extraBlocked);
  }
  if (env.MODERATION_POST_WARNING_REPLY === 'true') {
    next.postWarningReply = true;
  } else if (env.MODERATION_POST_WARNING_REPLY === 'false') {
    next.postWarningReply = false;
  }
  return next;
}

/**
 * Format a clean, safe Markdown audit report (all URLs/domains defanged) for $GITHUB_STEP_SUMMARY.
 */
export function buildSummaryMarkdown(target, verdict, executedActions) {
  const lines = [
    '## Comment Moderation Report',
    '',
    '| Field | Value |',
    '| :--- | :--- |',
    `| **Event** | \`${target.eventName}\` (\`${target.kind}\`) |`,
    `| **Author** | \`@${target.authorLogin || 'unknown'}\` (\`${target.authorAssociation || 'NONE'}\`) |`,
    `| **Verdict** | **\`${verdict.action}\`**${verdict.skippedReason ? ` (${verdict.skippedReason})` : ''} |`,
    `| **Score** | \`${verdict.score}/100\` (raw: \`${verdict.rawScore}\`) |`,
    `| **Actions Executed** | ${executedActions.length > 0 ? executedActions.map((a) => `\`${a}\``).join(', ') : '_none_'} |`,
  ];

  if (target.htmlUrl) {
    lines.push(`| **Target** | ${target.htmlUrl} |`);
  }

  if (verdict.defangedIndicators.length > 0) {
    lines.push(
      `| **Defanged Indicators** | ${verdict.defangedIndicators.map((i) => `\`${i}\``).join(', ')} |`,
    );
  }

  if (verdict.findings.length > 0) {
    lines.push('', '### Matched Signals', '', '| Rule ID | Weight | Category | Source | Detail |', '| :--- | ---: | :--- | :--- | :--- |');
    for (const f of verdict.findings) {
      const safeDetail = f.detail.replace(/\|/g, '\\|');
      lines.push(`| \`${f.id}\` | +${f.weight} | \`${f.category}\` | \`${f.source}\` | ${safeDetail} |`);
    }
  }

  lines.push('');
  return lines.join('\n');
}

/**
 * Orchestrate full moderation for a single GitHub Actions event.
 */
export async function moderateEvent({
  eventName,
  payload,
  config = loadConfig(),
  token = process.env.GITHUB_TOKEN || '',
  actionModeOverride = process.env.MODERATION_ACTION_MODE || '',
  fetchImpl = globalThis.fetch,
}) {
  const effectiveConfig = actionModeOverride
    ? { ...config, actionMode: actionModeOverride }
    : config;

  const target = extractTargetFromEvent(eventName, payload);
  if (!target) {
    return { skipped: true, reason: `unsupported-or-empty-event:${eventName}` };
  }

  target.edited = payload.action === 'edited';

  const ignoreTrust = target.kind === 'manual_test';
  const client = createGitHubClient(token, fetchImpl);

  // First pass analysis without network calls
  let verdict = analyzeComment(target.body, {
    config: effectiveConfig,
    ignoreTrust,
    metadata: {
      authorLogin: target.authorLogin,
      authorAssociation: target.authorAssociation,
    },
  });

  // Optional author account-age enrichment ONLY if base score is already suspicious
  const acctCfg = effectiveConfig.accountHeuristics || {};
  if (
    acctCfg.enabled &&
    !verdict.skippedReason &&
    target.kind !== 'manual_test' &&
    target.authorLogin &&
    token &&
    verdict.rawScore >= (acctCfg.minBaseScoreForBonus ?? 30) &&
    verdict.score < (effectiveConfig.thresholds?.delete ?? 90)
  ) {
    try {
      const user = await client.getUser(target.authorLogin);
      if (user?.created_at) {
        verdict = analyzeComment(target.body, {
          config: effectiveConfig,
          ignoreTrust,
          metadata: {
            authorLogin: target.authorLogin,
            authorAssociation: target.authorAssociation,
            authorCreatedAt: user.created_at,
          },
        });
      }
    } catch {
      // Non-fatal: continue with base verdict if user lookup fails
    }
  }

  const executedActions = await executeModerationAction(target, verdict, effectiveConfig, client);
  const summaryMarkdown = buildSummaryMarkdown(target, verdict, executedActions);

  return {
    skipped: false,
    target,
    verdict,
    executedActions,
    summaryMarkdown,
  };
}

async function main() {
  const eventName = process.env.GITHUB_EVENT_NAME || '';
  const eventPath = process.env.GITHUB_EVENT_PATH || '';

  if (!eventName || !eventPath || !fs.existsSync(eventPath)) {
    console.error('Error: GITHUB_EVENT_NAME and a readable GITHUB_EVENT_PATH are required.');
    process.exit(1);
  }

  const payload = JSON.parse(fs.readFileSync(eventPath, 'utf8'));
  const configPath = process.env.MODERATION_CONFIG_PATH || undefined;
  const config = applyEnvConfigOverrides(loadConfig(configPath), process.env);

  // Allow workflow_dispatch input to override actionMode (defaults to dry-run for manual tests)
  let actionModeOverride = config.actionMode || '';
  if (eventName === 'workflow_dispatch') {
    actionModeOverride = payload.inputs?.action_mode || 'dry-run';
  }

  const result = await moderateEvent({
    eventName,
    payload,
    config,
    token: process.env.GITHUB_TOKEN || '',
    actionModeOverride,
  });

  if (result.skipped) {
    console.log(`[moderation] Skipped: ${result.reason}`);
    return;
  }

  console.log(
    JSON.stringify(
      {
        event: result.target.eventName,
        author: result.target.authorLogin,
        association: result.target.authorAssociation,
        action: result.verdict.action,
        skippedReason: result.verdict.skippedReason,
        score: result.verdict.score,
        rawScore: result.verdict.rawScore,
        rules: result.verdict.findings.map((f) => `${f.id}(+${f.weight})`),
        defangedIndicators: result.verdict.defangedIndicators,
        executedActions: result.executedActions,
      },
      null,
      2,
    ),
  );

  const outputFile = process.env.GITHUB_OUTPUT;
  if (outputFile) {
    const sanitize = (v) => String(v ?? '').replace(/[\r\n]+/g, ' ');
    fs.appendFileSync(
      outputFile,
      [
        `action=${sanitize(result.verdict.action)}`,
        `score=${sanitize(result.verdict.score)}`,
        `raw_score=${sanitize(result.verdict.rawScore)}`,
        `defanged_indicators=${sanitize(result.verdict.defangedIndicators.join(','))}`,
      ].join('\n') + '\n',
      'utf8',
    );
  }

  const summaryFile = process.env.GITHUB_STEP_SUMMARY;
  if (summaryFile) {
    fs.appendFileSync(summaryFile, result.summaryMarkdown + '\n', 'utf8');
  }
}

const isMain =
  process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMain) {
  main().catch((err) => {
    console.error(`[moderation] Fatal error: ${err.message}`);
    process.exit(1);
  });
}
