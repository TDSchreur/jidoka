import { createContext, h, render } from 'preact';
import { useContext, useEffect, useRef, useState } from 'preact/hooks';
import htm from 'htm';
import { ago, compactTokens, costText, durationWords, freshTokens, sheetTime, timestamp, tokenCount, usageTotal, usdText } from '/assets/format.js';
import { Help } from '/assets/help.js';
import { GROUPS, STATIONS, STATION_NAME, findingCount, runHistory, shortSha, ticketProgress } from '/assets/history.js';

const html = htm.bind(h);

const STATUSES = ['running', 'blocked', 'done'];
const STATUS_LABEL = { running: 'Running', blocked: 'Blocked', done: 'Done' };
/** The status in sentence case; an unknown status shows as recorded. */
const statusLabel = (status) => STATUS_LABEL[status] ?? String(status);
const TICKET_STATUS = { pending: 'Pending', 'in-progress': 'In progress', done: 'Done' };
const REWORK_CAP = 3;
const POLL_MS = 3000;
const NOW_MS = 30000;
const THEMES = [
  ['system', 'System'],
  ['light', 'Light'],
  ['dark', 'Dark'],
  ['win95', 'Windows 95'],
];

const folders = (path) => String(path).split(/[\\/]+/).filter(Boolean);

/**
 * Maps each distinct Project path to a short name: its folder name, or "parent/folder" when two Projects
 * share a folder name. Linked worktrees report their own path, so they show as separate Projects.
 */
function projectNames(runs) {
  const paths = [...new Set(runs.map(projectOf).filter((path) => typeof path === 'string'))];
  const last = (path) => folders(path).at(-1) ?? path;
  const counts = new Map();
  for (const path of paths) counts.set(last(path), (counts.get(last(path)) ?? 0) + 1);
  return new Map(
    paths.map((path) => {
      const parts = folders(path);
      const name = counts.get(last(path)) > 1 && parts.length > 1 ? parts.slice(-2).join('/') : last(path);
      return [path, name];
    }),
  );
}

/** Projects hidden in this browser. */
function storedHiddenProjects() {
  try {
    const value = JSON.parse(localStorage.getItem('hidden-projects'));
    return new Set(Array.isArray(value) ? value.filter((path) => typeof path === 'string') : []);
  } catch {
    return new Set();
  }
}

/** The Project the page was opened on (`?project=<path>`), or null. */
function requestedProject() {
  try {
    return new URLSearchParams(location.search).get('project');
  } catch {
    return null;
  }
}

const ProjectNames = createContext(new Map());

/** The Project's name, with the full path as a tooltip. */
function ProjectName({ path }) {
  const name = useContext(ProjectNames).get(path) ?? path;
  return html`<span title=${path}>${name}</span>`;
}

/** Identifies a Run across Projects. Ids are global today; the Project keeps two rows from ever clashing. */
/** The Project a Run belongs to: its repository, so linked worktrees share a row, else where it was started. */
const projectOf = (run) => run.repository ?? run.project;
const runKey = (run) => `${projectOf(run)}\n${run.id}`;

// The most recently updated first; Runs without a timestamp go last, newest record first.
function compare(a, b) {
  const ta = timestamp(a.run);
  const tb = timestamp(b.run);
  if (ta !== null && tb !== null && ta !== tb) return tb - ta;
  if ((ta === null) !== (tb === null)) return ta === null ? 1 : -1;
  return b.index - a.index;
}

function storedTheme() {
  try {
    const stored = localStorage.getItem('theme');
    if (THEMES.some(([value]) => value === stored && value !== 'system')) return stored;
  } catch {
    /* storage unavailable: follow the system setting */
  }
  return 'system';
}

function applyTheme(choice) {
  if (choice !== 'system') document.documentElement.dataset.theme = choice;
  else delete document.documentElement.dataset.theme;
}

function ThemeSwitch() {
  const [theme, setTheme] = useState(storedTheme);
  const choose = (choice) => {
    setTheme(choice);
    applyTheme(choice);
    try {
      if (choice === 'system') localStorage.removeItem('theme');
      else localStorage.setItem('theme', choice);
    } catch {
      /* the choice still applies for this visit */
    }
  };
  return html`<fieldset class="theme">
    <legend>Theme</legend>
    ${THEMES.map(
      ([value, label]) => html`<label>
        <input
          type="radio"
          name="theme"
          value=${value}
          checked=${theme === value}
          onChange=${() => choose(value)}
        />
        ${' ' + label}
      </label>`,
    )}
  </fieldset>`;
}

/** The value as a URL when it is an absolute http(s) URL, else null. Only these become links. */
function httpUrl(value) {
  try {
    const url = new URL(String(value));
    return url.protocol === 'http:' || url.protocol === 'https:' ? url : null;
  } catch {
    return null;
  }
}

/** Whether a stored reference can open in the Reader: a local path to a Markdown file, which is all the server serves. */
const isReadable = (value) => !httpUrl(value) && /\.md$/i.test(String(value));

/** A link for a stored reference, only when it is an http(s) URL; nothing otherwise. */
function RefLink({ value, label }) {
  const url = httpUrl(value);
  return url ? html`<a href=${url.href} target="_blank" rel="noopener noreferrer">${label}</a>` : null;
}

/** A button styled as a link that opens a run's local document (a spec or ticket) in the Reader. */
function ReaderLink({ run, reference, children, label }) {
  const [open, setOpen] = useState(false);
  return html`<button type="button" class="link-button" aria-label=${label} onClick=${() => setOpen(true)}>${children}</button
    >${open ? html`<${Reader} run=${run} reference=${reference} onClose=${() => setOpen(false)} />` : null}`;
}

/** A run's local document in a modal dialog over the page, fetched on every open. Escape and Close close only the Reader. */
function Reader({ run, reference, onClose }) {
  const dialog = useRef(null);
  const [doc, setDoc] = useState(null);
  useEffect(() => {
    const element = dialog.current;
    if (!element.open) element.showModal();
    // Escape closes the topmost modal dialog, here this one, and fires `close`.
    const onNativeClose = () => onClose();
    element.addEventListener('close', onNativeClose);
    return () => element.removeEventListener('close', onNativeClose);
  }, []);
  useEffect(() => {
    let current = true;
    fetch(`api/runs/${encodeURIComponent(run.id)}/document?reference=${encodeURIComponent(reference)}`)
      .then(async (response) => {
        const body = await response.json().catch(() => ({}));
        if (response.ok) return { name: body.name, html: body.html };
        if (body.available === false) return { gone: body.path ?? reference };
        return { error: body.error ?? `Could not load the document (${response.status})` };
      })
      .catch((error) => ({ error: String(error.message ?? error) }))
      .then((result) => current && setDoc(result));
    return () => {
      current = false;
    };
  }, []);
  const heading = doc?.name ?? reference.split(/[\\/]/).pop();
  return html`<dialog
    ref=${dialog}
    class="reader"
    aria-labelledby="reader-title"
    onClick=${(event) => event.stopPropagation()}
  >
    <div class="reader-bar">
      <h2 id="reader-title">${heading}</h2>
      <button type="button" class="toggle reader-close" onClick=${() => dialog.current.close()}>Close</button>
    </div>
    ${doc === null
      ? html`<p class="reader-note" role="status">Loading…</p>`
      : doc.gone !== undefined
        ? html`<p class="reader-note">This document is no longer available (${doc.gone})</p>`
        : doc.error !== undefined
          ? html`<p class="reader-note">${doc.error}</p>`
          : // The server escapes raw HTML and keeps only http(s) links, so this Markdown is safe to inject.
            html`<div class="reader-doc" dangerouslySetInnerHTML=${{ __html: doc.html }}></div>`}
  </dialog>`;
}

/** Ticket progress and fresh tokens as chips: the context a Run's row shows. */
function ContextChips({ run }) {
  const progress = ticketProgress(run);
  const tokens = usageTotal(run);
  return html`${progress
      ? html`<span class="chip">Tickets${' '}${progress.done}/${progress.total}<span class="visually-hidden">${' done'}</span></span>`
      : null}${tokens !== null
      ? html`<span class="chip">Tokens${' '}${compactTokens(tokens)}<span class="visually-hidden">${' fresh'}</span>${run.usage.status === 'partial' ? ' (partial)' : ''}</span>`
      : null}`;
}

/** Where a row's tokens were spent: a ticket, the rework, or (in Build) no ticket. */
function rowBucket(row) {
  if (row.ticket) return row.ticket;
  if (row.rework) return 'Rework';
  return row.stage === 'build' ? 'No ticket' : '';
}

/** A short name for a ticket link: #202 for an issue, pull request or work item, else the last part of the path. */
function shortRef(url) {
  const number = url.pathname.match(/(?:issues|pull|pullrequest|workitems\/edit)\/(\d+)\/?$/);
  if (number) return `#${number[1]}`;
  return url.pathname.split('/').filter(Boolean).at(-1) ?? url.host;
}

/** A row's ticket in the token table: a short link with the whole URL as its tooltip, or the text as it is. */
function TicketRef({ value }) {
  const url = httpUrl(value);
  return url
    ? html`<a href=${url.href} title=${url.href} target="_blank" rel="noopener noreferrer"
        ><span class="visually-hidden">Ticket </span>${shortRef(url)}</a
      >`
    : value;
}

/** The display name of a stage id, or the id itself when it is not a known stage. */
function stageName(id) {
  return (GROUPS.find(([key]) => key === id) ?? [id, id])[1];
}

/** A routed model with its effort, such as `gpt-6, effort medium`. */
function routeChoiceText(choice) {
  return `${choice.model}${choice.effort ? `, effort ${choice.effort}` : ''}`;
}

/** The requested choice and its ordered alternatives as one text, such as `a, effort x > b, effort y`. */
function requestedText(entry) {
  const choices = [entry, ...(Array.isArray(entry.fallbacks) ? entry.fallbacks : [])];
  return `${choices.map(routeChoiceText).join(' > ')}${entry.override ? ' (override)' : ''}`;
}

/** What model routing requested per stage next to what the usage shows, from the run detail's `model_route`. */
function ModelRoute({ route }) {
  return html`<section aria-labelledby="model-route-heading">
    <h3 id="model-route-heading">Model routing <span>(${route.agent})</span></h3>
    <div class="table-scroll" role="region" aria-label="Requested model per stage and what was observed" tabindex="0">
      <table class="usage-table">
        <caption class="visually-hidden">Requested model per stage and what was observed</caption>
        <thead>
          <tr>
            <th scope="col" class="text">Stage</th>
            <th scope="col" class="text">Requested</th>
            <th scope="col" class="text">Observed</th>
          </tr>
        </thead>
        <tbody>
          ${route.stages.map(
            (entry) => html`<tr key=${entry.stage}>
              <td class="text">${stageName(entry.stage)}</td>
              <td class="text wrap">${requestedText(entry)}</td>
              <td class="text wrap">${entry.mismatch ? html`<strong>Mismatch: </strong>` : null}${entry.observed}</td>
            </tr>`,
          )}
        </tbody>
      </table>
    </div>
  </section>`;
}

/** The stage, model and ticket breakdown of a Run's token usage, with what is missing from it. */
function UsageDetail({ usage }) {
  const rows = Array.isArray(usage.rows) ? usage.rows : [];
  const total = rows.map(freshTokens).filter((n) => n !== null).reduce((a, b) => a + b, 0);
  const status =
    usage.status === 'tracked' ? 'Tracked' : usage.status === 'partial' ? 'Partial' : `Not tracked${usage.reason ? `: ${usage.reason}` : ''}`;
  // Fresh tokens and cache reads per model; a count no row reported stays null (n/a).
  const perModel = new Map();
  for (const row of rows) {
    const sum = perModel.get(row.model) ?? { fresh: null, cache_read: null };
    const fresh = freshTokens(row);
    if (fresh !== null) sum.fresh = (sum.fresh ?? 0) + fresh;
    if (row.cache_read != null) sum.cache_read = (sum.cache_read ?? 0) + row.cache_read;
    perModel.set(row.model, sum);
  }
  const models = [...perModel.entries()].sort(([a], [b]) => a.localeCompare(b));
  const noData = Array.isArray(usage.no_data) ? usage.no_data : [];
  const notes = Array.isArray(usage.notes) ? usage.notes : [];
  return html`<p>${status}</p>
    ${rows.length
      ? html`<div class="table-scroll" role="region" aria-label="Token usage by stage, model and ticket" tabindex="0">
            <table class="usage-table">
              <caption class="visually-hidden">Token usage by stage, model and ticket</caption>
              <thead>
                <tr>
                  <th scope="col" class="text">Stage</th>
                  <th scope="col" class="text">Model</th>
                  <th scope="col" class="text">Effort</th>
                  <th scope="col" class="text">Ticket</th>
                  <th scope="col">Fresh</th>
                  <th scope="col">Input</th>
                  <th scope="col">Cache read</th>
                  <th scope="col">Cache write</th>
                  <th scope="col">Output</th>
                  <th scope="col">Reasoning</th>
                  <th scope="col">Subagents</th>
                  <th scope="col">Est. cost</th>
                </tr>
              </thead>
              <tbody>
                ${rows.map(
                  (row, index) => html`<tr key=${index}>
                    <td class="text">${stageName(row.stage)}</td>
                    <td class="text wrap">${row.model}</td>
                    <td class="text">${Array.isArray(row.efforts) && row.efforts.length ? row.efforts.join('/') : '-'}</td>
                    <td class="text wrap"><${TicketRef} value=${rowBucket(row)} /></td>
                    <td>${tokenCount(freshTokens(row))}</td>
                    <td>${tokenCount(row.input)}</td>
                    <td>${tokenCount(row.cache_read)}</td>
                    <td>${tokenCount(row.cache_write)}</td>
                    <td>${tokenCount(row.output)}</td>
                    <td>${tokenCount(row.reasoning)}</td>
                    <td>${row.subagents ? tokenCount(freshTokens(row.subagents)) : '-'}</td>
                    <td>${usdText(row.cost_usd)}</td>
                  </tr>`,
                )}
              </tbody>
              <tfoot>
                <tr>
                  <th scope="row" colspan="4" class="text">Total fresh</th>
                  <td>${tokenCount(total)}</td>
                  <td colspan="6"></td>
                  <td class="wrap">${costText(usage.cost, true)}</td>
                </tr>
              </tfoot>
            </table>
          </div>
          ${models.length
            ? html`<div class="table-scroll" role="region" aria-label="Token usage and estimated cost per model" tabindex="0">
                <table class="usage-table model-table">
                  <caption class="visually-hidden">Token usage and estimated cost per model</caption>
                  <thead>
                    <tr>
                      <th scope="col" class="text">Model</th>
                      <th scope="col">Fresh</th>
                      <th scope="col">Cache read</th>
                      <th scope="col">Est. cost</th>
                    </tr>
                  </thead>
                  <tbody>
                    ${models.map(
                      ([model, tokens]) => html`<tr key=${model}>
                        <td class="text wrap">${model}</td>
                        <td>${tokenCount(tokens.fresh)}</td>
                        <td>${tokenCount(tokens.cache_read)}</td>
                        <td>${costText(usage.cost?.by_model?.[model])}</td>
                      </tr>`,
                    )}
                  </tbody>
                </table>
              </div>`
            : null}
          <p class="usage-note">
            Fresh tokens are input excluding cache reads, plus cache writes and output. Cache reads are shown beside
            them, not inside. Reasoning is part of output. n/a means the log did not report it; it is not zero. Est. cost is a token-based
            estimate at API list prices (Claude and, where OpenAI publishes a price, Codex models), not what a
            subscription is charged; a model without a price is unknown, never zero, and a total that includes
            one is marked partial.
          </p>`
      : null}
    ${noData.length ? html`<p>No data for: ${noData.map(stageName).join(', ')}</p>` : null}
    ${notes.length ? html`<ul class="summaries">${notes.map((note, index) => html`<li key=${index}>${note}</li>`)}</ul>` : null}`;
}

const PR_STATE = { open: 'Open', draft: 'Draft', merged: 'Merged', closed: 'Closed' };

/** The state of the Run's pull request in words, once the server has read it for that pull request. */
function PrStateLabel({ run }) {
  const status = run.pr_status;
  if (!status || status.url !== run.pr || !PR_STATE[status.state]) return null;
  return html`<span class=${`pr-state ${status.state}`}>${PR_STATE[status.state]}</span>`;
}

function ContextLinks({ run }) {
  const named = (label) => html`${label}<span class="visually-hidden">${` of ${run.title}`}</span>`;
  const pr = run.pr ? html`<${RefLink} value=${run.pr} label=${named('Pull request')} />` : null;
  const spec = !run.spec
    ? null
    : httpUrl(run.spec)
      ? html`<${RefLink} value=${run.spec} label=${named('Spec')} />`
      : isReadable(run.spec)
        ? html`<${ReaderLink} run=${run} reference=${run.spec} label=${`View spec of ${run.title}`}>View</${ReaderLink}>`
        : null;
  return pr || spec
    ? html`<span class="links">${pr}${spec}</span>`
    : null;
}

const reworkLabel = (count) =>
  count <= REWORK_CAP ? `${count}/${REWORK_CAP}` : `${count} (past the cap of ${REWORK_CAP})`;

function Updated({ run, now }) {
  const ts = timestamp(run);
  if (ts === null) return html`<span class="updated">Updated: not reported</span>`;
  const date = new Date(ts);
  return html`<span class="updated">
    Updated${' '}<time datetime=${date.toISOString()} title=${localDateTime(date)}
      >${ago(now - ts)}</time
    >
  </span>`;
}

/**
 * One active Run on the line: its title (opens the detail), a rail of the four stations with a marker at the
 * current one, the position in words, and a meta line. Amber marks Runs that need attention.
 */
function LineRow({ run, now, onOpen, group }) {
  const index = STATIONS.indexOf(run.stage);
  const blocked = run.status === 'blocked';
  const station = index === -1 ? String(run.stage) : GROUPS[index][1];
  const where = blocked ? `${station}, blocked` : station;
  const attention = needsYou(run);
  const reason = blocked ? run.blocking_reason : null;
  const rework = Number.isInteger(run.rework) && run.rework > 0 ? run.rework : null;
  return html`<li class=${attention ? 'line-row needs-attention' : 'line-row'} style=${`--station: ${index}`}>
    <h3 class="line-title">
      <button type="button" class="line-open" data-run-key=${runKey(run)} onClick=${() => onOpen(runKey(run))}>
        ${run.title}
      </button>
    </h3>
    <div class="rail" aria-hidden="true">
      ${STATIONS.map(
        (id, at) => html`<span key=${id} class=${at < index ? 'station past' : at === index ? 'station current' : 'station'}></span>`,
      )}
      ${index === -1 ? null : html`<span class="rail-marker"></span>`}
    </div>
    <p class="where">${where}${attention ? ' · Needs you' : ''}</p>
    <div class="meta">
      <span class="meta-project"><${ProjectName} path=${projectOf(run)} /></span>
      <${ContextChips} run=${run} />
      ${group ? html`<span class="chip">Group: ${group}</span>` : null}
      ${rework !== null ? html`<span class="chip">Rework${' '}${reworkLabel(rework)}${findingCount(run, 'open') ? ` · ${findingCount(run, 'open')} open` : ''}</span>` : null}
      <${ContextLinks} run=${run} /><${PrStateLabel} run=${run} />
      <${Updated} run=${run} now=${now} />
    </div>
    ${reason || run.activity ? html`<div class="line-notes">
      ${reason ? html`<p class="line-reason">${reason}</p>` : null}
      ${run.activity ? html`<p>${run.activity}</p>` : null}
    </div>` : null}
  </li>`;
}

/** A time as the sheet shows it, with the exact moment for machines. */
function SheetTime({ at, now }) {
  const date = new Date(at);
  if (Number.isNaN(date.getTime())) return null;
  return html`<time datetime=${date.toISOString()}>${sheetTime(at, now)}</time>`;
}

/** A small text button that copies `value`, then says so for a moment, and for screen readers in a live region. */
function CopyButton({ value, what }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return undefined;
    const timer = setTimeout(() => setCopied(false), 2000);
    return () => clearTimeout(timer);
  }, [copied]);
  const copy = async () => {
    let done = false;
    try {
      await navigator.clipboard.writeText(value);
      done = true;
    } catch {
      /* no clipboard permission: fall back to selecting a throwaway field */
    }
    if (!done) {
      const field = document.createElement('textarea');
      field.value = value;
      field.setAttribute('readonly', '');
      field.style.position = 'fixed';
      field.style.opacity = '0';
      document.body.append(field);
      field.select();
      try {
        done = document.execCommand('copy');
      } catch {
        done = false;
      }
      field.remove();
    }
    if (done) setCopied(true);
  };
  return html`<span class="copy"
    ><button type="button" class="text-button" onClick=${copy}>
      ${copied ? 'Copied' : 'Copy'}<span class="visually-hidden">${` ${what}`}</span>
    </button>
    <span class="visually-hidden" role="status">${copied ? `Copied ${what}` : ''}</span></span
  >`;
}

/** The skills a stage used: quiet word chips, one per distinct skill. */
function SkillChips({ reports }) {
  const skills = [...new Set(reports.filter((r) => r.kind === 'skill').map((r) => r.text))];
  return skills.length
    ? html`<ul class="skills" aria-label="Skills used">${skills.map((skill) => html`<li key=${skill} class="skill">${skill}</li>`)}</ul>`
    : null;
}

/** Activity reports as a list of when and what. */
function ReportList({ reports, now, showTicket = false }) {
  const activity = reports.filter((r) => r.kind !== 'skill');
  return activity.length
    ? html`<ul class="reports">
        ${activity.map(
          (report, index) => html`<li key=${index}>
            <${SheetTime} at=${report.at} now=${now} /><span>${showTicket && report.ticket != null ? html`<${TicketRef} value=${String(report.ticket)} />${' '}` : null}${report.text}</span>
          </li>`,
        )}
      </ul>`
    : null;
}

/** A blocked or resumed moment, a pause or an idle gap as one line with its time. */
function EventLine({ event, now }) {
  if (event.kind === 'pause' || event.kind === 'idle') {
    const text = event.kind === 'idle'
      ? `Idle ${durationWords(event.to - event.at)}`
      : `${event.name} · ${event.resumedAt !== null ? `resumed after ${durationWords(event.resumedAt - event.at)}` : 'not resumed yet'}`;
    return html`<p class=${`pass-event ${event.kind}`}>${text}${' · '}<${SheetTime} at=${event.at} now=${now} /></p>`;
  }
  return html`<p class=${`pass-event ${event.kind === 'blocked' ? 'blocked' : 'resumed'}`}>
    ${event.kind === 'blocked' ? (event.reason ? `Blocked: ${event.reason}` : 'Blocked') : 'Resumed'}${' · '}<${SheetTime} at=${event.at} now=${now} />
  </p>`;
}

function TicketList({ run, tickets, now, gateResults = run.gates }) {
  return html`<ol class="ticket-list">
    ${tickets.map(({ ticket, reports }) => {
      const verification = gateResults?.findLast((result) => result.gate === 'tickets-verified'
        && result.stage === 'build' && result.ticket === ticket.reference
        && result.work_attempt != null && result.work_attempt === ticket.work_attempt);
      return html`<li key=${ticket.reference} class=${ticket.status === 'done' ? 'ticket done' : 'ticket'}>
        <p class="ticket-line">
          <span class="ticket-status">${TICKET_STATUS[ticket.status] ?? String(ticket.status)}</span>
          <span class="ticket-name"><${TicketRef} value=${String(ticket.reference)} />${' '}${isReadable(ticket.reference)
            ? html`<${ReaderLink} run=${run} reference=${String(ticket.reference)}>${ticket.title}</${ReaderLink}>`
            : ticket.title}</span>
        </p>
        ${verification?.passed && verification.commit
          ? html`<p class="ticket-verification">Verification recorded at <code>${shortSha(verification.commit)}</code></p>`
          : verification && !verification.passed ? html`<p class="ticket-verification">Verification failed</p>` : null}
        <${SkillChips} reports=${reports} />
        <${ReportList} reports=${reports} now=${now} />
      </li>`;
    })}
  </ol>`;
}

/** The outcome of a finding in words; the hole beside it repeats the state, never alone. */
function FindingOutcome({ finding }) {
  const reason = typeof finding.reason === 'string' && finding.reason ? finding.reason : null;
  if (finding.state === 'fixed') {
    return finding.fix_commit ? html`Fixed in${' '}<code>${shortSha(finding.fix_commit)}</code>` : 'Fixed';
  }
  if (finding.state === 'dismissed') return reason ? `Dismissed: ${reason}` : 'Dismissed';
  if (finding.state === 'deferred') return reason ? `Deferred: ${reason}` : 'Deferred';
  return 'Open';
}

/** The pull request comment a Finding came from, as a link, when it has one. */
function ReviewCommentLink({ finding }) {
  const url = httpUrl(finding.review_comment?.url);
  return url
    ? html`<p class="finding-comment"><a href=${url.href} target="_blank" rel="noopener noreferrer" aria-label=${`Review comment for ${finding.id}`}>Review comment</a></p>`
    : null;
}

/** Findings as defect tags: a hole whose look carries the state, the id, its source (the check) and location, the text, then the outcome.
 * Without `outcome` the list shows the Findings as raised: every hole is open. */
function FindingList({ findings, label, outcome }) {
  return html`<ul class="findings" aria-label=${label}>
    ${findings.map(
      (f) => html`<li key=${f.id} class=${`finding ${outcome ? f.state : 'open'}`}>
        <span class="finding-hole" aria-hidden="true"></span>
        <div class="finding-body">
          <p class="finding-head">
            <strong class="finding-id">${f.id}</strong>${' '}
            <span class="finding-check">from ${f.check}</span>${' '}
            ${f.location ? html`<code class="finding-location">${f.location}</code>` : null}
          </p>
          <p class="finding-text">${f.text}</p>
          <${ReviewCommentLink} finding=${f} />
          ${outcome ? html`<p class="finding-outcome"><${FindingOutcome} finding=${f} /></p>` : null}
        </div>
      </li>`,
    )}
  </ul>`;
}

const STATION_STATE = { done: 'done', current: 'current', blocked: 'current, blocked', discarded: 'discarded', ahead: 'not reached' };

/** A stop's Findings: its heading line, then each list. */
function StopFindings({ findings }) {
  return html`${findings.heading ? html`<p class="sent-back-note">${findings.heading}</p>` : null}
    ${findings.lists.map((list) => html`<${FindingList} key=${list.label} findings=${list.findings} label=${list.label} outcome=${list.outcome} />`)}`;
}

/**
 * One stop on the route, a Pass or a Station: its mark and name, when it started and how long it ran (a Pass), the
 * tokens and cost spent in it (a Station), then what the Run recorded there.
 */
function Stop({ run, stop, now }) {
  const label = stop.kind === 'pass' && stop.rework !== null ? `${stop.name} · Rework ${stop.rework <= REWORK_CAP ? stop.rework : `${stop.rework} (past the cap of ${REWORK_CAP})`}` : stop.name;
  const classes = ['stop', stop.state, stop.kind === 'pass' && stop.rework !== null ? 'rework-pass' : '', stop.sentBack ? 'sent-back' : ''].filter(Boolean).join(' ');
  const { progress, tokens, cost } = stop;
  const { unticketed } = stop;
  return html`<li class=${classes}>
    <span class="mark" aria-hidden="true"></span>
    <div class="stop-head">
      <h3>${label}<span class="visually-hidden">${`, ${STATION_STATE[stop.state]}`}</span></h3>
      ${progress || unticketed || tokens !== null || cost
        ? html`<span class="stop-meta">
            ${progress ? html`<span class="ticket-count">${progress.done} of ${progress.total} tickets done</span>` : null}
            ${unticketed ? html`<span class="ticket-count">Unticketed work</span>` : null}
            ${tokens !== null ? html`<span class="stop-tokens">${compactTokens(tokens)}<span class="visually-hidden">${' fresh tokens'}</span></span>` : null}
            ${cost ? html`<span class="stop-cost"><span class="visually-hidden">Estimated cost </span>${costText(cost, true)}</span>` : null}
          </span>`
        : null}
    </div>
    ${stop.kind === 'pass'
      ? html`<p class="pass-when">
          <${SheetTime} at=${stop.start} now=${now} />${stop.duration !== null ? html`${' · '}<span class="pass-duration">${durationWords(stop.duration)}</span>` : null}
        </p>`
      : null}
    ${stop.activities.map((activity) => html`<p key=${activity} class="pass-activity">${activity}</p>`)}
    ${stop.events.map((event, index) => html`<${EventLine} key=${index} event=${event} now=${now} />`)}
    ${stop.summary ? html`<p class="stop-summary">${stop.summary}</p>` : null}
    ${stop.kind === 'station' && stop.rework !== null ? html`<p class="rework"><span class="chip">Rework${' '}${reworkLabel(stop.rework)}</span></p>` : null}
    <${SkillChips} reports=${stop.reports} />
    <${ReportList} reports=${stop.reports} now=${now} showTicket=${stop.kind === 'pass'} />
    ${stop.tickets.length ? html`<${TicketList} run=${run} tickets=${stop.tickets} now=${now} gateResults=${stop.verification} />` : null}
    <${StopFindings} findings=${stop.findings} />
  </li>`;
}

/** Reports that belong to no station, no pass or no listed ticket, and summaries of stages with no pass, so nothing is dropped silently. */
function OtherReports({ reports, events, summaries, now }) {
  if (!reports.length && !events.length && !summaries.length) return null;
  return html`<section class="other-reports" aria-labelledby="other-reports-title">
    <h3 id="other-reports-title">Other reports</h3>
    ${summaries.map(([name, text]) => html`<p key=${name} class="other-summary">${name}: ${text}</p>`)}
    ${events.map((event, index) => html`<${EventLine} key=${index} event=${event} now=${now} />`)}
    <${SkillChips} reports=${reports} />
    <${ReportList} reports=${reports} now=${now} showTicket=${true} />
  </section>`;
}

/** Tickets no pass started, when the timeline has no first Build pass to list them under. */
function UnstartedTickets({ run, tickets, now }) {
  if (!tickets.length) return null;
  return html`<section class="unstarted-tickets" aria-labelledby="unstarted-title">
    <h3 id="unstarted-title">Tickets</h3>
    <${TicketList} run=${run} tickets=${tickets} now=${now} />
  </section>`;
}

/** The pull request as a link with its state in words, once the server has read that pull request. */
function PrLink({ run }) {
  if (!run.pr) return null;
  const url = httpUrl(run.pr);
  const status = run.pr_status;
  const known = status && status.url === run.pr;
  const state = known ? (PR_STATE[status.state] ? PR_STATE[status.state].toLowerCase() : 'state unknown') : null;
  return html`<span class="status-item">
    ${url ? html`<a href=${url.href} target="_blank" rel="noopener noreferrer">PR ${shortRef(url)}</a>` : `PR ${run.pr}`}
    ${state ? html`${' '}<span class=${`pr-word ${known && status.state}`} title=${status.state === 'unknown' ? status.reason : null}>${state}</span>` : null}
    ${known && status.state === 'unknown' && status.reason ? html`:${' '}<span class="pr-reason">${status.reason}</span>` : null}
  </span>`;
}

const GATE_STATUS = {
  'awaiting-live-check': 'Awaiting live check',
  unknown: 'Unknown',
};

/** The Findings a Rework exit included: `F1=behavior, F2=wording`, or the one Finding an older record kept. */
function reworkFindings(exit) {
  if (Array.isArray(exit.findings) && exit.findings.every((f) => f && typeof f.id === 'string')) {
    return exit.findings.map((f) => `${f.id}=${f.classification}`).join(', ');
  }
  return exit.finding;
}

/** How a pass ended. A Rework names the stage it left and the one it went to; older exits without one went to Build. */
function exitLabel(pass) {
  const exit = pass.exit;
  switch (exit?.outcome) {
    case 'accepted': return 'Accepted';
    case 'override': return `Override (${exit.reason})`;
    case 'merged': return 'PR merge observed';
    case 'rework': {
      const from = STATION_NAME[pass.stage] ?? pass.stage;
      const to = STATION_NAME[pass.to] ?? 'Build';
      return `Started Rework ${exit.number} from ${from} to ${to} (${reworkFindings(exit)})`;
    }
    default: return null;
  }
}

function GateEvidence({ result }) {
  const parts = [result.check, result.ticket, result.work_attempt ? `attempt ${result.work_attempt}` : null,
    result.commit ? `commit ${result.commit}` : null, result.evidence].filter(Boolean);
  return parts.length ? html`<p class="gate-evidence">Evidence: ${parts.join(' · ')}</p>` : null;
}

function StageGates({ passes }) {
  return html`<section class="stage-gates" aria-labelledby="gate-heading">
    <h3 id="gate-heading">Stage gates</h3>
    ${passes.map((pass) => html`
      <div class="gate-stage">
        <h4>${STATION_NAME[pass.stage] ?? pass.stage}${pass.rework ? ` · Rework ${pass.rework}` : ''}</h4>
        <div>
          ${pass.exit ? html`<p class="gate-exit">${exitLabel(pass)}</p>` : null}
          ${pass.gates.length ? html`<ul>${pass.gates.map((gate) => html`
            <li class="gate">
              <div class="gate-title"><span class="gate-name">${gate.name}:</span> <span class="gate-status">${GATE_STATUS[gate.status] ?? gate.status}</span></div>
              <p class="gate-description">${gate.reason ?? gate.description}</p>
              ${gate.detail ? html`<p class="gate-evidence">Evidence: ${gate.detail}</p>` : null}
              ${gate.results?.map((result) => html`<${GateEvidence} result=${result} />`)}
            </li>`)}</ul>` : null}
        </div>
      </div>`)}
  </section>`;
}

function CompletionLabel({ run }) {
  if (run.status !== 'done') return null;
  const completion = run.completion;
  const text = completion?.kind === 'ci'
    ? `${completion.outcome === 'no-ci' ? 'No CI' : 'CI passed'} on ${completion.head}`
    : completion?.kind === 'merged' ? 'PR merge observed'
    : completion?.kind === 'override' ? `Override (${completion.reason})`
    : completion?.kind === 'ci-skipped' ? `CI skipped on ${completion.head} (${completion.reason})`
    : completion?.kind === 'discarded' ? 'Workspace discarded'
    : 'Reason unavailable';
  return html`<span class="status-item">Completion ${text}</span>`;
}

/** Asks the server to read the Run's pull request from its host now; the Run follows a merge or a close. */
async function syncRun(id) {
  const response = await fetch(`/api/runs/${encodeURIComponent(id)}/sync`, {
    method: 'POST',
    headers: { 'X-Session-Token': sessionToken() },
  });
  if (!response.ok) throw new Error('Sync failed');
  return response.json();
}

const SYNC_RESULT = {
  open: 'Pull request is still open.',
  draft: 'Pull request is still a draft.',
  merged: 'Pull request is merged.',
  closed: 'Pull request was closed without merging.',
};

/** Reads the pull request now instead of waiting for the next automatic check, and says what it found. */
function CheckPrButton({ run, onSynced }) {
  const [check, setCheck] = useState({ busy: false, text: '' });
  const merged = run.pr_status?.url === run.pr && run.pr_status?.state === 'merged';
  if (!run.pr || (merged && !check.text)) return null;
  const start = async () => {
    setCheck({ busy: true, text: 'Checking the pull request…' });
    try {
      const status = await syncRun(run.id);
      const text =
        SYNC_RESULT[status.state] ?? `The pull request could not be read${status.reason ? `: ${status.reason}` : '.'}`;
      setCheck({ busy: false, text });
      await onSynced();
    } catch {
      setCheck({ busy: false, text: 'The dashboard could not check the pull request.' });
    }
  };
  return html`<span class="status-item">
    <button type="button" class="text-button" disabled=${check.busy} onClick=${start}>
      Check PR<span class="visually-hidden">${` of ${run.title}`}</span>
    </button>
    <span class="pr-reason" role="status">${check.text}</span>
  </span>`;
}

/** The change group a Run belongs to: its runs (those on this dashboard open their own sheet), what this run waits on and its milestones. */
function DetailGroup({ group, run, runs, now, onOpenRun }) {
  const mine = group.members.find((member) => member.run === run.id);
  const dependencies = mine?.dependencies ?? [];
  const milestones = (group.milestones ?? []).filter((milestone) => milestone.runs?.includes(run.id));
  return html`<section class="detail-group" aria-labelledby="detail-group-heading">
    <h3 id="detail-group-heading">Change group</h3>
    <p class="detail-group-title">${group.title}</p>
    ${group.summary ? html`<p class="detail-group-meta">${group.summary}</p>` : null}
    <p class="detail-group-meta">Spec: <${LinkOrText} value=${group.spec} /></p>
    <h4>Runs</h4>
    <ul class="detail-group-runs">
      ${group.members.map((member) => {
        const [state, style] = memberPrState(member);
        const name = member.missing ? `Run ${member.run}` : member.title;
        const here = member.run === run.id;
        const other = here ? null : runs.find((candidate) => candidate.id === member.run);
        return html`<li key=${member.run}>
          ${other ? html`<button type="button" class="link" onClick=${() => onOpenRun(other)}>${name}</button>` : html`<strong>${name}</strong>`}${here ? ' (this run)' : null}
          ${member.repository ? html`${' '}<span class="group-repo"><${ProjectName} path=${member.repository} /></span>` : null}
          ${' '}<span class=${`pr-state ${style}`}>${state}</span>
        </li>`;
      })}
    </ul>
    ${dependencies.length
      ? html`<h4>This run waits on</h4>
          <ul class="detail-group-list">
            ${dependencies.map((dep) => {
              const at = typeof dep.checked_at === 'number' ? dep.checked_at : null;
              return html`<li key=${dep.id}>${dep.description}: ${dep.status}, <strong>${dep.cleared ? 'cleared' : 'pending'}</strong>${at !== null ? html`${' '}(last checked <${SheetTime} at=${at} now=${now} />)` : null}</li>`;
            })}
          </ul>`
      : null}
    ${milestones.length
      ? html`<h4>Milestones</h4>
          <ul class="detail-group-list">
            ${milestones.map((milestone) => html`<li key=${milestone.id}>${milestone.text}: <strong>${milestone.confirmed ? 'confirmed' : 'pending'}</strong></li>`)}
          </ul>`
      : null}
  </section>`;
}

/** The Run's route card in a native modal dialog on the right. The browser handles focus containment and Escape. */
function Detail({ run, runs, now, onClose, onDelete, onSynced, onOpenRun, group }) {
  const [gateData, setGateData] = useState(null);
  useEffect(() => {
    let active = true;
    let busy = false;
    async function refreshGates() {
      if (busy) return;
      busy = true;
      try {
        const response = await fetch(`/api/runs/${encodeURIComponent(run.id)}`, { cache: 'no-store' });
        if (!response.ok) throw new Error('Could not load gate status');
        const data = await response.json();
        if (active) setGateData(data);
      } catch {
        if (active) setGateData({ checks_unavailable: 'Could not load gate and check status from the server.' });
      } finally {
        busy = false;
      }
    }
    refreshGates();
    const timer = setInterval(refreshGates, POLL_MS);
    return () => { active = false; clearInterval(timer); };
  }, [run.id]);

  const dialog = useRef(null);
  // The listener below is added once; it calls whatever `onClose` is current.
  const closing = useRef(onClose);
  closing.current = onClose;
  // Whether the current press began on the backdrop, so a drag out of the sheet is not a backdrop click.
  const pressedBackdrop = useRef(false);
  useEffect(() => {
    const element = dialog.current;
    if (!element.open) element.showModal();
    // Escape has no hook of its own: the browser closes the dialog and fires `close`.
    const onNativeClose = () => closing.current();
    element.addEventListener('close', onNativeClose);
    return () => element.removeEventListener('close', onNativeClose);
  }, []);
  // Close the dialog and tell the page now, rather than waiting for the `close` event.
  const dismiss = () => {
    dialog.current.close();
    closing.current();
  };
  const ts = timestamp(run);
  const active = run.status !== 'done';
  const blocked = run.status === 'blocked';
  const spec = run.spec ? httpUrl(run.spec) : null;
  const localSpec = run.spec && !spec ? String(run.spec) : null;
  const rework = Number.isInteger(run.rework) && run.rework > 0 ? run.rework : null;
  const total = usageTotal(run);
  const { stops, other } = runHistory(run, now);
  // The facts column holds what is true of the Run as a whole; the route column holds what happened along the way.
  const gatePasses = gateData?.stage_gates?.filter((pass) => pass.gates.length || pass.exit) ?? [];
  const hasChecksUnavailable = Boolean(gateData?.checks_unavailable);
  const hasSkipped = Boolean(gateData?.checks?.skipped?.length);
  const hasRecordedSkipped = Boolean(gateData?.recorded_skipped_checks?.length);
  const hasModelRoute = Boolean(gateData?.model_route?.stages?.length);
  const hasFacts = Boolean(group) || gatePasses.length > 0 || hasChecksUnavailable || hasSkipped || hasRecordedSkipped || hasModelRoute;
  return html`<dialog
    ref=${dialog}
    class="detail"
    aria-labelledby="detail-title"
    onPointerDown=${(event) => {
      pressedBackdrop.current = event.target === event.currentTarget;
    }}
    onClick=${(event) => {
      // A click on the backdrop lands on the dialog itself; the body fills the rest of the sheet.
      if (event.target === event.currentTarget && pressedBackdrop.current) dismiss();
      pressedBackdrop.current = false;
    }}
  >
    <div class="detail-body">
      <div class="detail-bar">
        <button type="button" class="toggle detail-close" onClick=${dismiss}>
          <span class="detail-close-wide">Close</span><span class="detail-close-compact">Back</span>
        </button>
      </div>
      <h2 id="detail-title">${run.title}</h2>
      <p class="detail-sub">
        <span><${ProjectName} path=${projectOf(run)} /></span>
        ${run.mode ? html`<span>${run.mode}</span>` : null}
        ${run.branch ? html`<span class="branch"><code>${run.branch}</code><${CopyButton} value=${run.branch} what="branch" /></span>` : null}
      </p>
      ${active && run.activity ? html`<p class="detail-activity">${run.activity}</p>` : null}
      <div class=${blocked ? 'status-row blocked' : 'status-row'}>
        <span class=${STATUSES.includes(run.status) ? `badge ${run.status}` : 'badge'}>${statusLabel(run.status)}</span>
        <${CompletionLabel} run=${run} />
        <${PrLink} run=${run} />
        <${CheckPrButton} run=${run} onSynced=${onSynced} />
        ${spec ? html`<span class="status-item"><a href=${spec.href} title=${spec.href} target="_blank" rel="noopener noreferrer">Spec ${shortRef(spec)}</a></span>` : null}
        ${localSpec ? html`<span class="status-item">Spec ${isReadable(localSpec) ? html`<${ReaderLink} run=${run} reference=${localSpec}>View</${ReaderLink}>` : localSpec}</span>` : null}
        ${rework !== null ? html`<span class="status-item">Rework${' '}${reworkLabel(rework)}</span>` : null}
        ${ts !== null ? html`<span class="status-item status-updated">Updated${' '}<${SheetTime} at=${ts} now=${now} /></span>` : null}
        ${blocked && run.blocking_reason ? html`<p class="status-reason">${run.blocking_reason}</p>` : null}
      </div>
      <div class=${hasFacts ? 'detail-layout has-facts' : 'detail-layout'}>
        ${hasFacts ? html`<aside class="detail-facts" aria-label="Run facts">
          ${group ? html`<${DetailGroup} group=${group} run=${run} runs=${runs} now=${now} onOpenRun=${onOpenRun} />` : null}
          ${gatePasses.length ? html`<${StageGates} passes=${gatePasses} />` : null}
          ${hasChecksUnavailable ? html`<p role="status">Check selection unavailable: ${gateData.checks_unavailable}</p>` : null}
          ${hasSkipped ? html`<section aria-labelledby="skipped-heading">
            <h3 id="skipped-heading">Checks currently skipped</h3>
            <ul>${gateData.checks.skipped.map((check) => html`<li>${check.name}: ${check.reason}</li>`)}</ul>
          </section>` : null}
          ${hasRecordedSkipped ? html`<section aria-labelledby="recorded-skipped-heading">
            <h3 id="recorded-skipped-heading">Checks skipped when recorded${gateData.recorded_skipped_rework ? ` · Rework ${gateData.recorded_skipped_rework}` : ''}</h3>
            <ul>${gateData.recorded_skipped_checks.map((check) => html`<li>${check.name}: ${check.reason}</li>`)}</ul>
          </section>` : null}
          ${hasModelRoute ? html`<${ModelRoute} route=${gateData.model_route} />` : null}
        </aside>` : null}
        <div class="detail-route">
          <ol class="route" aria-label="Route">
            ${stops.map((stop, index) => html`<${Stop} key=${index} run=${run} stop=${stop} now=${now} />`)}
          </ol>
          <${UnstartedTickets} run=${run} tickets=${other.tickets} now=${now} />
          <${OtherReports} reports=${other.reports} events=${other.events} summaries=${other.summaries} now=${now} />
          ${run.usage
            ? html`<details class="usage" open=${active}>
                <summary>
                  Token usage${total !== null ? html`<span class="usage-total">${tokenCount(total)}${' fresh'}</span>` : null}${run.usage.cost
                    ? html`<span class="usage-total">${'Est. cost '}${costText(run.usage.cost, true)}</span>`
                    : null}
                </summary>
                <${UsageDetail} usage=${run.usage} />
              </details>`
            : null}
        </div>
      </div>
      <div class="detail-foot">
        <dl class="ids">
          ${run.repository
            ? html`<div><dt>Repository</dt><dd><code>${run.repository}</code><${CopyButton} value=${run.repository} what="repository" /></dd></div>`
            : null}
          <div><dt>Run id</dt><dd><code>${run.id}</code><${CopyButton} value=${String(run.id)} what="run id" /></dd></div>
        </dl>
        <div class="foot-line">
          <p class="note">Skills and activity are reported by the agent and may be incomplete.</p>
          <button type="button" class="text-button detail-delete" onClick=${() => onDelete(run)}>
            Delete run…<span class="visually-hidden">${` ${run.title}`}</span>
          </button>
        </div>
      </div>
    </div>
  </dialog>`;
}

/** Exact timestamps use day-first order while retaining the browser's local timezone. */
function localDateTime(date) {
  return date.toLocaleString('en-GB');
}

/** The day a Run completed, by its last update: Today, Yesterday, the date, or Undated without a time. */
function dayLabel(ts, now) {
  if (ts === null) return 'Undated';
  const day = (ms) => new Date(ms).setHours(0, 0, 0, 0);
  const days = Math.round((day(now) - day(ts)) / 86400000);
  if (days <= 0) return 'Today';
  if (days === 1) return 'Yesterday';
  return new Date(ts).toLocaleDateString(undefined, { weekday: 'short', day: 'numeric', month: 'short', year: 'numeric' });
}

/** Finished Runs in a compact table, newest first, grouped by day. Clear completed removes their records after confirming. */
function ShippedLog({ entries, now, onOpen, onClear }) {
  const groups = [];
  for (const entry of entries) {
    const label = dayLabel(timestamp(entry.run), now);
    if (groups.at(-1)?.label !== label) groups.push({ label, runs: [] });
    groups.at(-1).runs.push(entry.run);
  }
  return html`<section class="shipped" aria-labelledby="shipped-title">
    <div class="shipped-head">
      <h2 id="shipped-title">Completed<span class="count">${` (${entries.length})`}</span></h2>
      <button type="button" class="text-button" onClick=${onClear}>
        Clear completed…<span class="visually-hidden">${` ${entries.length} runs`}</span>
      </button>
    </div>
    <div class="table-scroll" role="region" aria-labelledby="shipped-title" tabindex="0">
      <table class="shipped-table">
        <caption class="visually-hidden">Completed runs, newest first, grouped by day</caption>
        <thead>
          <tr>
            <th scope="col">Run</th>
            <th scope="col">Project</th>
            <th scope="col">Pull request</th>
            <th scope="col">Fresh tokens</th>
            <th scope="col">Completed</th>
          </tr>
        </thead>
        ${groups.map(
          (group) => html`<tbody key=${group.label}>
            <tr class="day">
              <th scope="rowgroup" colspan="5">${group.label}</th>
            </tr>
            ${group.runs.map((run) => {
              const tokens = usageTotal(run);
              const ts = timestamp(run);
              return html`<tr key=${runKey(run)}>
                <td>
                  <button type="button" class="link log-open" data-run-key=${runKey(run)} onClick=${() => onOpen(runKey(run))}>
                    ${run.title}
                  </button>${run.completion?.kind === 'discarded' ? html`${' '}<span class="chip">Discarded</span>` : null}${findingCount(run, 'deferred') ? html`${' '}<span class="chip">${findingCount(run, 'deferred')} deferred</span>` : null}
                </td>
                <td><${ProjectName} path=${projectOf(run)} /></td>
                <td class="pr-cell">${run.pr ? html`<${RefLink} value=${run.pr} label=${html`Pull request<span class="visually-hidden">${` of ${run.title}`}</span>`} />` : html`<span class="not-set">None</span>`}${' '}<${PrStateLabel} run=${run} /></td>
                <td class="num">${tokens === null ? 'n/a' : compactTokens(tokens)}</td>
                <td>
                  ${ts === null
                    ? html`<span class="not-set">Not reported</span>`
                    : html`<time datetime=${new Date(ts).toISOString()} title=${localDateTime(new Date(ts))}>${ago(now - ts)}</time>`}
                </td>
              </tr>`;
            })}
          </tbody>`,
        )}
      </table>
    </div>
  </section>`;
}

/** Shown instead of the board while there are no Runs. */
function Welcome({ onHelp }) {
  return html`<section class="welcome" aria-labelledby="welcome-title">
    <h2 id="welcome-title">Welcome to Jidoka</h2>
    <p>
      No Runs yet. In your project, ask your coding agent to run <code>/jidoka</code> to select a workflow, or choose
      <code>/jidoka-full</code>, <code>/jidoka-balanced</code>, or <code>/jidoka-fast</code> directly. Its Run appears here and follows the work from Define to a pull
      request.
    </p>
    <p>Not sure what the Stages, Needs you or Rework mean? <button type="button" class="link" onClick=${onHelp}>Read the Help</button>.</p>
  </section>`;
}

/** A native modal asking before something is deleted. Cancel has focus first; closing returns focus to what opened it. */
function Confirm({ title, children, confirmLabel, onConfirm, onCancel }) {
  const dialog = useRef(null);
  const cancelling = useRef(onCancel);
  cancelling.current = onCancel;
  useEffect(() => {
    const element = dialog.current;
    if (!element.open) element.showModal();
    // Escape closes the dialog and fires `close`.
    const onNativeClose = () => cancelling.current();
    element.addEventListener('close', onNativeClose);
    return () => element.removeEventListener('close', onNativeClose);
  }, []);
  return html`<dialog ref=${dialog} class="confirm" aria-labelledby="confirm-title">
    <h2 id="confirm-title">${title}</h2>
    ${children}
    <div class="confirm-buttons">
      <button type="button" class="toggle" autofocus onClick=${() => dialog.current.close()}>Cancel</button>
      <button type="button" class="toggle danger" onClick=${onConfirm}>${confirmLabel}</button>
    </div>
  </dialog>`;
}

/** How often the page asks whether the same server is still running. */
const SERVER_CHECK_MS = 5000;

/** The process id of the server that served this page. */
const servedBy = () => document.querySelector('meta[name="server-pid"]')?.content ?? '';

/** Whether something the visitor is reading or confirming is open: a dialog or the Projects menu. */
const somethingOpen = () => Boolean(document.querySelector('dialog[open], details.projects-menu[open]'));

/**
 * Reloads the page once another server answers, such as after an update restarted it, so the visitor always sees
 * the latest dashboard and holds a valid session token. It waits while a dialog or the Projects menu is open, and
 * while the server cannot be reached.
 */
function useReloadOnNewServer() {
  useEffect(() => {
    const page = servedBy();
    if (!page) return;
    let changed = false;
    const timer = setInterval(async () => {
      if (!changed) {
        try {
          const response = await fetch('/api/info', { cache: 'no-store' });
          if (!response.ok) return;
          const info = await response.json();
          changed = String(info.pid) !== page;
        } catch {
          return; /* the server is down, for instance while it restarts: ask again later */
        }
      }
      if (changed && !somethingOpen()) location.reload();
    }, SERVER_CHECK_MS);
    return () => clearInterval(timer);
  }, []);
}

/** The token this server put in the page; deleting needs it. */
const sessionToken = () => document.querySelector('meta[name="session-token"]')?.content ?? '';

/** Deletes the Run record; a Run that is already gone counts as deleted. */
async function deleteRun(id) {
  const response = await fetch(`/api/runs/${encodeURIComponent(id)}`, {
    method: 'DELETE',
    headers: { 'X-Session-Token': sessionToken() },
  });
  return response.ok || response.status === 404;
}

/** Polls the Run list; `runs` stays null until the first answer and `failed` is set while the server is unreachable. */
function useRuns() {
  const [state, setState] = useState({ runs: null, failed: false, lastOk: null });
  const reload = useRef(() => {});
  useEffect(() => {
    let active = true;
    async function refresh() {
      try {
        const response = await fetch('/api/runs', { cache: 'no-store' });
        if (!response.ok) throw new Error('Failed to load runs');
        const data = await response.json();
        if (!Array.isArray(data)) throw new Error('Unexpected response');
        if (active) setState({ runs: data, failed: false, lastOk: Date.now() });
      } catch {
        if (active) setState((current) => ({ ...current, failed: true }));
      }
    }
    reload.current = refresh;
    refresh();
    const timer = setInterval(refresh, POLL_MS);
    return () => {
      active = false;
      clearInterval(timer);
    };
  }, []);
  return { ...state, reload: () => reload.current() };
}

/** Polls the change groups with their members; `null` while unknown, and after any failure (an older server has no groups). */
function useGroups() {
  const [groups, setGroups] = useState(null);
  useEffect(() => {
    let active = true;
    async function refresh() {
      try {
        const response = await fetch('/api/groups', { cache: 'no-store' });
        if (!response.ok) throw new Error('Failed to load groups');
        const list = await response.json();
        if (!Array.isArray(list)) throw new Error('Unexpected response');
        const views = await Promise.all(
          list.map(async (group) => {
            // A group deleted since the list was read, or unreadable, is left out; the others still show.
            try {
              const detail = await fetch(`/api/groups/${encodeURIComponent(group.id)}`, { cache: 'no-store' });
              return detail.ok ? await detail.json() : null;
            } catch {
              return null;
            }
          }),
        );
        if (active) setGroups(views.filter((group) => group && Array.isArray(group.members)));
      } catch {
        if (active) setGroups(null);
      }
    }
    refresh();
    const timer = setInterval(refresh, POLL_MS);
    return () => {
      active = false;
      clearInterval(timer);
    };
  }, []);
  return groups;
}

// Each stored state with its words (as `group inspect` prints them) and its style.
const MEMBER_PR_STATE = {
  open: ['open', 'open'],
  draft: ['a draft', 'draft'],
  merged: ['merged', 'merged'],
  closed: ['closed without merge', 'closed'],
  unknown: ['unknown', 'unknown'],
};

/** The pull request state of a group member as [words, style]. */
function memberPrState(member) {
  if (member.missing) return ['run missing', 'missing'];
  if (!member.pr) return ['no pull request recorded', 'none'];
  return MEMBER_PR_STATE[member.pr_status?.state] ?? ['unchecked', 'unchecked'];
}

/** A link when the value is an http(s) URL, else the text itself (a local path). */
function LinkOrText({ value, label }) {
  const url = httpUrl(value);
  return url ? html`<a href=${url.href} target="_blank" rel="noopener noreferrer">${label ?? value}</a>` : html`<span class="path">${value}</span>`;
}

function GroupMember({ member, now }) {
  const [state, style] = memberPrState(member);
  const checked = typeof member.pr_status?.checked_at === 'number' ? member.pr_status.checked_at : null;
  return html`<li class="group-member">
    <p class="group-member-head">
      <strong>${member.missing ? `Run ${member.run}` : member.title}</strong>
      ${member.repository ? html`${' '}<span class="group-repo"><${ProjectName} path=${member.repository} /></span>` : null}
    </p>
    <p>
      ${member.pr ? html`<${LinkOrText} value=${member.pr} label="Pull request" />` : 'Pull request'}${' '}<span class=${`pr-state ${style}`}>${state}</span>
      ${checked !== null ? html`${' '}<span class="group-checked">Last checked <${SheetTime} at=${checked} now=${now} /></span>` : null}
    </p>
    ${member.dependencies?.length
      ? html`<ul class="group-deps" aria-label=${`Waiting on, for ${member.missing ? member.run : member.title}`}>
          ${member.dependencies.map((dep) => {
            const at = typeof dep.checked_at === 'number' ? dep.checked_at : null;
            return html`<li key=${dep.id}>
              Waits on ${dep.description}: ${dep.status}, <strong>${dep.cleared ? 'cleared' : 'pending'}</strong>${at !== null
                ? html`${' '}(last checked <${SheetTime} at=${at} now=${now} />)`
                : null}
            </li>`;
          })}
        </ul>`
      : null}
  </li>`;
}

function GroupMilestones({ group, now }) {
  const nameOf = (id) => group.members.find((member) => member.run === id)?.title ?? id;
  return html`<h4>Milestones</h4>
    <ul class="group-milestones">
      ${group.milestones.map(
        (milestone) => html`<li key=${milestone.id}>
          <strong>${milestone.text}</strong>:${' '}
          ${milestone.confirmed
            ? html`confirmed${typeof milestone.confirmed_at === 'number' ? html`${' '}<${SheetTime} at=${milestone.confirmed_at} now=${now} />` : null}`
            : 'pending'}${milestone.evidence ? html`${', '}<${LinkOrText} value=${milestone.evidence} label="Evidence" />` : null}.
          ${milestone.runs?.length ? ` Waiting runs: ${milestone.runs.map(nameOf).join(', ')}.` : ' No run waits on it.'}
        </li>`,
      )}
    </ul>`;
}

function GroupRow({ group, now }) {
  const [expanded, setExpanded] = useState(false);
  const panel = `group-panel-${group.id}`;
  return html`<li class="group-row">
    <div class="group-head">
      <button type="button" class="link group-toggle" aria-expanded=${String(expanded)} aria-controls=${panel} onClick=${() => setExpanded(!expanded)}>
        ${group.title}
      </button>
      <span class="group-summary">${group.summary}</span>
      <span class="group-spec">Spec: <${LinkOrText} value=${group.spec} /></span>
    </div>
    ${expanded
      ? html`<div class="group-panel" id=${panel}>
          <h3>Runs in ${group.title}</h3>
          ${group.members.length
            ? html`<ul class="group-members">${group.members.map((member) => html`<${GroupMember} key=${member.run} member=${member} now=${now} />`)}</ul>`
            : html`<p class="empty">No runs attached.</p>`}
          ${group.milestones?.length ? html`<${GroupMilestones} group=${group} now=${now} />` : null}
        </div>`
      : null}
  </li>`;
}

/** Change groups: a read-only view over runs that stay in their repository views; nothing here changes the run counts. */
function GroupSection({ groups, now }) {
  if (!groups?.length) return null;
  return html`<section class="groups" aria-labelledby="groups-title">
    <h2 id="groups-title">Change groups<span class="count">${` (${groups.length})`}</span></h2>
    <ul class="group-list">${groups.map((group) => html`<${GroupRow} key=${group.id} group=${group} now=${now} />`)}</ul>
  </section>`;
}

/** Whether the page can reach the server: a dot that pulses when the state changes, with the state in words. */
function Connection({ failed, lastOk, now }) {
  const state = failed ? 'offline' : lastOk === null ? 'connecting' : 'connected';
  const label = { offline: 'Offline', connecting: 'Connecting…', connected: 'Connected' }[state];
  const age = state === 'offline' && lastOk !== null ? `last contact ${ago(now - lastOk)}` : '';
  return html`<p class=${`connection ${state}`}>
    <span class="pulse" key=${state} aria-hidden="true"></span>
    <span role="status">${label}</span>${age ? html`<span class="connection-age">${` · ${age}`}</span>` : null}
  </p>`;
}

/** The current time, refreshed so relative times keep counting. */
function useNow() {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), NOW_MS);
    return () => clearInterval(timer);
  }, []);
  return now;
}

const TITLE = 'Jidoka';
/** A missing attention indication leaves a blocked Run visible. */
const needsYou = (run) => run.status === 'blocked' && run.needs_you !== false;


const supportsNotifications = () => typeof Notification === 'function';
const permission = () => (supportsNotifications() ? Notification.permission : 'unsupported');

function storedNotifications() {
  try {
    return localStorage.getItem('notifications') === 'on';
  } catch {
    return false;
  }
}

/**
 * Opt-in browser notifications "Needs you in <Project>: <title>". The Runs already waiting on the first
 * load are only remembered; a notification goes out only for a Run that starts waiting after that.
 * `state` is 'unsupported', 'denied', 'off' or 'on'.
 */
function useNotifications(runs, names, hiddenProjects) {
  const [wanted, setWanted] = useState(storedNotifications);
  const [perm, setPerm] = useState(permission);
  const state = perm === 'unsupported' || perm === 'denied' ? perm : wanted && perm === 'granted' ? 'on' : 'off';
  const known = useRef(null);
  useEffect(() => {
    if (!runs) return;
    const waitingNow = runs.filter(needsYou);
    if (known.current !== null && state === 'on') {
      for (const run of waitingNow) {
        if (known.current.has(runKey(run))) continue;
        if (hiddenProjects.has(projectOf(run))) continue;
        try {
          const note = new Notification(`Needs you in ${names.get(projectOf(run)) ?? projectOf(run)}: ${run.title}`, { tag: `needs-you-${runKey(run)}` });
          note.onclick = () => window.focus();
        } catch {
          /* the browser refused to show it: nothing else to do */
        }
      }
    }
    known.current = new Set(waitingNow.map(runKey));
  }, [runs]);
  const remember = (on) => {
    setWanted(on);
    try {
      if (on) localStorage.setItem('notifications', 'on');
      else localStorage.removeItem('notifications');
    } catch {
      /* the choice still applies for this visit */
    }
  };
  const toggle = async () => {
    if (state === 'on') return remember(false);
    if (state !== 'off') return;
    let result = perm;
    if (result === 'default') {
      try {
        result = await Notification.requestPermission();
      } catch {
        result = 'denied';
      }
      setPerm(result);
    }
    remember(result === 'granted');
  };
  return { state, toggle };
}

function NotificationsToggle({ state, onToggle }) {
  const disabled = state === 'unsupported' || state === 'denied';
  const label =
    state === 'unsupported'
      ? 'Notifications are not supported by this browser'
      : state === 'denied'
        ? 'Notifications are blocked in the browser settings'
        : null;
  return html`<button
    type="button"
    class="toggle"
    aria-pressed=${String(state === 'on')}
    disabled=${disabled}
    title=${label}
    onClick=${onToggle}
  >
    Notify me${disabled ? html`<span class="visually-hidden">${` (${label})`}</span>` : null}
  </button>`;
}

/**
 * The andon strip: the top of the board says whether anything needs you. Quiet, it is one line with how many
 * Runs are on the line. Lit (amber), it lists each waiting Run with its Project and status reason; selecting one
 * opens its detail. Only the summary is a live region, so a change is announced once, not the whole list.
 */
function Andon({ waiting, active, filtered, onFilter, onOpen }) {
  const needs = waiting.length
    ? waiting.length === 1
      ? '1 run needs you'
      : `${waiting.length} runs need you`
    : 'Nothing needs you.';
  return html`<section class=${waiting.length ? 'andon lit' : 'andon'} aria-label="Needs you">
    <div class="andon-head">
      <p class="andon-summary">
        <span role="status">${needs}</span>${waiting.length ? null : ` ${active} ${active === 1 ? 'run' : 'runs'} on the line.`}
      </p>
      ${waiting.length || filtered
        ? html`<button type="button" class="toggle andon-filter" aria-pressed=${String(filtered)} onClick=${onFilter}>
            Show only these
          </button>`
        : null}
    </div>
    ${waiting.length
      ? html`<ul class="andon-list">
          ${waiting.map(
            (run) => html`<li key=${runKey(run)}>
              <button type="button" class="andon-run" data-run-key=${runKey(run)} onClick=${() => onOpen(runKey(run))}>
                <span class="andon-run-title">${run.title}</span>
                <span class="andon-run-project"><${ProjectName} path=${projectOf(run)} /></span>
                ${run.blocking_reason ? html`<span class="andon-run-reason">${run.blocking_reason}</span>` : null}
              </button>
            </li>`,
          )}
        </ul>`
      : null}
  </section>`;
}

/**
 * Every Project with Runs or hidden in this browser, each with Hide or Restore and Delete. Hiding is remembered in
 * this browser and keeps the Runs; Delete removes the Project's Run records after the confirm dialog.
 */
function ProjectsMenu({ projects, hiddenProjects, counts, onHide, onDelete }) {
  const names = useContext(ProjectNames);
  const menu = useRef(null);
  useEffect(() => {
    // A click outside closes the menu, as Escape does.
    const onOutside = (event) => {
      if (menu.current?.open && !menu.current.contains(event.target)) menu.current.open = false;
    };
    document.addEventListener('pointerdown', onOutside);
    return () => document.removeEventListener('pointerdown', onOutside);
  }, []);
  const onKeyDown = (event) => {
    if (event.key === 'Escape' && menu.current?.open) {
      menu.current.open = false;
      menu.current.querySelector('summary')?.focus();
    }
  };
  return html`<details class="projects-menu" ref=${menu} onKeyDown=${onKeyDown}>
    <summary>Projects (${projects.length})</summary>
    <div class="projects-panel">
    <ul class="projects-list">
      ${projects.map((project) => {
        const hidden = hiddenProjects.has(project);
        const name = names.get(project) ?? project;
        return html`<li key=${project} class=${hidden ? 'hidden-project' : null}>
          <span class="projects-name"><${ProjectName} path=${project} /></span>
          <span class="projects-count">${hidden ? 'Hidden' : `${counts.get(project) ?? 0} ${counts.get(project) === 1 ? 'run' : 'runs'}`}</span>
          <button
            type="button"
            class="text-button"
            aria-label=${`${hidden ? 'Restore' : 'Hide'} ${name}`}
            onClick=${() => onHide(project, !hidden)}
          >
            ${hidden ? 'Restore' : 'Hide'}
          </button>
          ${counts.get(project)
            ? html`<button
                type="button"
                class="text-button"
                aria-label=${`Delete ${name}`}
                onClick=${() => onDelete(project)}
              >
                Delete
              </button>`
            : null}
        </li>`;
      })}
    </ul>
    <p class="projects-note">Hidden projects are remembered in this browser. Their runs are kept.</p>
    </div>
  </details>`;
}

function App() {
  const { runs, failed, lastOk, reload } = useRuns();
  const groups = useGroups();
  // The group each run is in: its title goes on the run's row, the whole group on its detail.
  const groupOfRun = new Map((groups ?? []).flatMap((group) => group.members.map((member) => [member.run, group])));
  useReloadOnNewServer();
  const now = useNow();
  const [onlyWaiting, setOnlyWaiting] = useState(false);
  const [wanted] = useState(requestedProject);
  const [hiddenProjects, setHiddenProjects] = useState(storedHiddenProjects);
  const changeHidden = (project, hidden) => {
    const next = new Set(hiddenProjects);
    if (hidden) next.add(project);
    else next.delete(project);
    setHiddenProjects(next);
    try {
      localStorage.setItem('hidden-projects', JSON.stringify([...next]));
    } catch {
      /* the choice still applies until the page is reloaded */
    }
  };
  const visibleRuns = runs?.filter((run) => !hiddenProjects.has(projectOf(run))) ?? null;
  const waiting = visibleRuns ? visibleRuns.filter(needsYou).length : 0;
  const names = projectNames(runs ?? []);
  const notifications = useNotifications(runs, names, hiddenProjects);
  useEffect(() => {
    document.title = waiting ? `(${waiting}) ${TITLE}` : TITLE;
  }, [waiting]);
  // What the visitor is asked to confirm deleting.
  const [pending, setPending] = useState(null);
  const [helpOpen, setHelpOpen] = useState(false);
  const closeHelp = () => {
    setHelpOpen(false);
    // The opener may be gone (the welcome message left); fall back to the header button.
    setTimeout(() => {
      if (!document.activeElement || document.activeElement === document.body)
        document.querySelector('.help-open')?.focus();
    });
  };
  const [deleteError, setDeleteError] = useState('');
  const confirmDelete = async () => {
    const targets = pending.runs;
    const project = pending.project;
    setPending(null);
    let failures = 0;
    for (const run of targets) {
      try {
        if (!(await deleteRun(run.id))) failures += 1;
      } catch {
        failures += 1;
      }
    }
    setDeleteError(
      failures ? `Could not delete ${failures} of ${targets.length} ${targets.length === 1 ? 'run' : 'runs'}.` : '',
    );
    if (project && !failures) changeHidden(project, false);
    await reload();
    // The row and the button that opened the dialog are gone: keep focus on the board.
    document.querySelector('main')?.focus();
  };
  let text = 'Loading runs…';
  if (failed) text = 'Unable to load runs. Check that the Jidoka server is running.';
  else if (deleteError) text = deleteError;
  else if (runs) {
    if (!runs.length) text = '';
    else if (!visibleRuns.length) text = 'All projects are hidden.';
    else text = '';
  }
  const indexed = (visibleRuns ?? []).map((run, index) => ({ run, index }));
  // Runs needing attention first, then the Project the page was opened on (`?project=`), then the most recent.
  const attentionFirst = (a, b) => Number(needsYou(b.run)) - Number(needsYou(a.run));
  const first = (run) => Number(projectOf(run) === wanted);
  const byPriority = (a, b) => attentionFirst(a, b) || first(b.run) - first(a.run) || compare(a, b);
  const line = indexed
    .filter((entry) => entry.run.status !== 'done' && (!onlyWaiting || needsYou(entry.run)))
    .sort(byPriority);
  // Newest first, so the day groups run from today backwards.
  const shipped = onlyWaiting ? [] : indexed.filter((entry) => entry.run.status === 'done').sort(compare);
  const projects = [...new Set([...(runs ?? []).map(projectOf), ...hiddenProjects])]
    .filter((path) => typeof path === 'string')
    .sort(
      (a, b) =>
        String(names.get(a) ?? a).localeCompare(String(names.get(b) ?? b)) || String(a).localeCompare(String(b)),
    );
  const counts = new Map();
  for (const run of runs ?? []) counts.set(projectOf(run), (counts.get(projectOf(run)) ?? 0) + 1);
  // The open detail is a Run id; it is looked up in the latest full list, so refreshes update it.
  const [openKey, setOpenKey] = useState(null);
  const lastOpened = useRef(null);
  // The control that opened the detail (a row title or a Run in the andon strip), to give focus back to.
  const opener = useRef(null);
  const openRun = openKey === null ? null : (runs ?? []).find((run) => runKey(run) === openKey);
  const open = (key) => {
    lastOpened.current = key;
    opener.current = document.activeElement;
    setOpenKey(key);
  };
  const close = () => setOpenKey(null);
  // Another run's sheet from inside this one: focus goes back to the control that opened the first sheet.
  const switchTo = (run) => {
    lastOpened.current = runKey(run);
    setOpenKey(runKey(run));
  };
  useEffect(() => {
    // The Run is no longer listed: close the detail, so it does not come back if the Run returns.
    if (openKey !== null && runs && !openRun) setOpenKey(null);
  }, [openKey, runs]);
  useEffect(() => {
    // Back to what opened the detail, once it is gone: the same control, else another for the same Run.
    if (openKey === null && lastOpened.current !== null) {
      const same = opener.current?.isConnected ? opener.current : null;
      const key = CSS.escape(String(lastOpened.current));
      const target =
        same ??
        document.querySelector(`.line [data-run-key="${key}"], .shipped [data-run-key="${key}"]`) ??
        document.querySelector(`[data-run-key="${key}"]`);
      target?.focus();
      // The control is gone (its Run left): keep focus on the board.
      if (!target || document.activeElement !== target) document.querySelector('main')?.focus();
      lastOpened.current = null;
      opener.current = null;
    }
  }, [openKey]);
  // The sticky top's height (--top-height), so the page scrolls a focused control below it into view, and its
  // toolbar's height (--toolbar-height), which scrolls away on narrow screens.
  const top = useRef(null);
  useEffect(() => {
    const element = top.current;
    const toolbar = element?.querySelector('.toolbar');
    if (!element || !toolbar || typeof ResizeObserver !== 'function') return;
    const style = document.documentElement.style;
    const observer = new ResizeObserver(() => {
      style.setProperty('--top-height', `${element.offsetHeight}px`);
      style.setProperty('--toolbar-height', `${toolbar.offsetHeight}px`);
    });
    observer.observe(element);
    observer.observe(toolbar);
    return () => observer.disconnect();
  }, []);
  return html`<${ProjectNames.Provider} value=${names}>
    <main tabindex="-1">
      <div class="top" ref=${top}>
        <div class="toolbar">
          <${NotificationsToggle} state=${notifications.state} onToggle=${notifications.toggle} />
          <button type="button" class="toggle help-open" onClick=${() => setHelpOpen(true)}>Help</button>
          ${projects.length
            ? html`<${ProjectsMenu}
                projects=${projects}
                hiddenProjects=${hiddenProjects}
                counts=${counts}
                onHide=${changeHidden}
                onDelete=${(project) => setPending({ project, runs: runs.filter((run) => projectOf(run) === project) })}
              />`
            : null}
          <${Connection} failed=${failed} lastOk=${lastOk} now=${now} />
        </div>
        ${visibleRuns
          ? html`<${Andon}
            waiting=${visibleRuns
              .map((run, index) => ({ run, index }))
              .filter((entry) => needsYou(entry.run))
              .sort(compare)
              .map((entry) => entry.run)}
            active=${visibleRuns.filter((run) => run.status !== 'done').length}
            filtered=${onlyWaiting}
            onFilter=${() => setOnlyWaiting((current) => !current)}
            onOpen=${open}
          />`
          : null}
        <p id="message" role="status" class=${failed || deleteError ? 'error' : ''}>${text}</p>
        ${visibleRuns?.length
          ? html`<section class="line" aria-labelledby="line-title">
              <div class="line-head">
                <h2 id="line-title">On the line<span class="count">${` (${line.length})`}</span></h2>
                <ol class="stations" aria-hidden="true">
                  ${STATIONS.map((id, at) => html`<li key=${id}>${GROUPS[at][1]}</li>`)}
                </ol>
              </div>
              ${line.length
                ? html`<ul class="line-rows">
                    ${line.map((entry) => html`<${LineRow} key=${runKey(entry.run)} run=${entry.run} now=${now} onOpen=${open} group=${groupOfRun.get(entry.run.id)?.title} />`)}
                  </ul>`
                : html`<p class="empty">${onlyWaiting ? 'Nothing needs you right now.' : 'Nothing on the line.'}</p>`}
            </section>`
          : null}
      </div>
      <${GroupSection} groups=${groups} now=${now} />
      ${runs && !runs.length ? html`<${Welcome} onHelp=${() => setHelpOpen(true)} />` : null}
      ${shipped.length
        ? html`<${ShippedLog}
            entries=${shipped}
            now=${now}
            onOpen=${open}
            onClear=${() => setPending({ shipped: true, runs: shipped.map((entry) => entry.run) })}
          />`
        : null}
      ${helpOpen ? html`<${Help} onClose=${closeHelp} reworkCap=${REWORK_CAP} />` : null}
      ${pending
        ? html`<${Confirm}
            title=${pending.project
              ? `Delete ${names.get(pending.project) ?? pending.project}?`
              : pending.shipped
                ? `Clear ${pending.runs.length} completed ${pending.runs.length === 1 ? 'run' : 'runs'}?`
                : 'Delete this run?'}
            confirmLabel=${pending.shipped ? 'Clear completed' : 'Delete'}
            onConfirm=${confirmDelete}
            onCancel=${() => setPending(null)}
          >
            <p>
              ${pending.project
                ? `This removes all ${pending.runs.length} run records for this project from the dashboard.`
                : pending.shipped
                  ? `This removes the records of the completed runs from the dashboard.`
                  : html`This removes the record of <strong>${pending.runs[0].title}</strong> from the dashboard.`}
              The repository, worktrees, branches and pull requests stay as they are.
            </p>
          <//>`
        : null}
      ${openRun
        ? html`<${Detail}
            key=${runKey(openRun)}
            run=${openRun}
            runs=${runs}
            now=${now}
            onClose=${close}
            onDelete=${(run) => setPending({ runs: [run] })}
            onSynced=${reload}
            onOpenRun=${switchTo}
            group=${groupOfRun.get(openRun.id)}
          />`
        : null}
    </main>
  <//>`;
}

render(html`<${App} />`, document.querySelector('#app'));
// The theme is a set-once preference, so it sits in the footer, next to the version.
render(html`<${ThemeSwitch} />`, document.querySelector('#theme-switch'));
