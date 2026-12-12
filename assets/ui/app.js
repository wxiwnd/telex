(() => {
  'use strict';

  const INTENT_REPLY = {
    handoff: true,
    question: true,
    'review-request': true,
    alert: false,
    status: false,
    note: false,
    answer: false,
    ack: false,
  };

  const FOLDERS = [
    { id: 'inbox', label: '收件箱' },
    { id: 'unread', label: '未读' },
    { id: 'sent', label: '已发送' },
    { id: 'all', label: '含过期全部' },
  ];

  const state = {
    authenticated: false,
    csrf: '',
    domain: 'local',
    view: 'tower',
    overview: null,
    bucket: 'all',
    roleFilter: null,
    flowFilter: null,
    // Mail state
    mailRole: '',
    mailFolder: 'inbox',
    mailSearch: '',
    mailIntent: 'all',
    mailEntries: { new: [], sent: [] },
    mailSelectedThreadId: null,
    mailThreadMessages: [],
    mailMarkSeen: false,
    mailComposeMode: false,
    mailReplyAll: false,
    composeTo: [],
    // Roles & diagnostics
    showArchived: false,
    rolesList: [],
    doctorIssues: [],
  };

  const $ = (id) => document.getElementById(id);
  const els = {
    authScreen: $('auth-screen'),
    authVersion: $('auth-version'),
    loginForm: $('login-form'),
    loginPassword: $('login-password'),
    loginHelp: $('login-help'),
    loginSubmit: $('login-submit'),
    appShell: $('app-shell'),
    brandDomain: $('brand-domain'),
    tabs: Array.from(document.querySelectorAll('[role="tab"]')),
    panels: {
      tower: $('panel-tower'),
      mail: $('panel-mail'),
      roles: $('panel-roles'),
      diagnostics: $('panel-diagnostics'),
    },
    navUnread: $('nav-unread'),
    navRoles: $('nav-roles'),
    navIssues: $('nav-issues'),
    refreshBtn: $('refresh-btn'),
    logoutBtn: $('logout-btn'),
    openCompose: $('open-compose'),
    globalError: $('global-error'),
    globalErrorText: $('global-error-text'),
    dismissError: $('dismiss-error'),
    // Tower
    pendingStrip: $('pending-strip'),
    pendingCount: $('pending-count'),
    pendingList: $('pending-list'),
    towerFilterLabel: $('tower-filter-label'),
    clearTowerFilter: $('clear-tower-filter'),
    bucketBtns: Array.from(document.querySelectorAll('#bucket-filters [data-bucket]')),
    towerThreadsBody: $('tower-threads-body'),
    flowsCount: $('flows-count'),
    towerFlowsBody: $('tower-flows-body'),
    rosterSummary: $('roster-summary'),
    towerRoster: $('tower-roster'),
    towerFeed: $('tower-feed'),
    // Mail
    mailRoleSelect: $('mail-role-select'),
    mailNewBtn: $('mail-new-btn'),
    mailFolders: $('mail-folders'),
    mailRoleQuick: $('mail-role-quick'),
    mailSearch: $('mail-search'),
    mailIntent: $('mail-intent'),
    mailList: $('mail-list'),
    mailReadingPane: $('mail-reading-pane'),
    mailReadingTitle: $('mail-reading-title'),
    mailReadingMeta: $('mail-reading-meta'),
    mailMarkSeenWrap: $('mail-mark-seen-wrap'),
    mailMarkSeen: $('mail-mark-seen'),
    mailAckBtn: $('mail-ack-btn'),
    mailReadingMessages: $('mail-reading-messages'),
    mailReplyWrap: $('mail-reply-wrap'),
    mailReplyForm: $('mail-reply-form'),
    replyFrom: $('reply-from'),
    replyIntent: $('reply-intent'),
    replyBody: $('reply-body'),
    replyHelp: $('reply-help'),
    replyTargets: $('reply-targets'),
    replyAllToggle: $('reply-all-toggle'),
    replySubmit: $('reply-submit'),
    // Compose
    mailComposePane: $('mail-compose-pane'),
    composeCancel: $('compose-cancel'),
    composeForm: $('compose-form'),
    composeFrom: $('compose-from'),
    composeToPicker: $('compose-to-picker'),
    composeCc: $('compose-cc'),
    composeBcc: $('compose-bcc'),
    composeIntent: $('compose-intent'),
    composeDerived: $('compose-derived'),
    composeSubject: $('compose-subject'),
    composeBody: $('compose-body'),
    composePayload: $('compose-payload'),
    composeMarkdown: $('compose-markdown'),
    composeHelp: $('compose-help'),
    composeSubmit: $('compose-submit'),
    // Roles & Diagnostics
    rolesShowArchived: $('roles-show-archived'),
    roleAddForm: $('role-add-form'),
    newRoleAddr: $('new-role-addr'),
    newRoleDisplay: $('new-role-display'),
    newRoleHuman: $('new-role-human'),
    roleAddHelp: $('role-add-help'),
    rolesBody: $('roles-body'),
    rebuildIndexBtn: $('rebuild-index-btn'),
    diagHelp: $('diag-help'),
    doctorBody: $('doctor-body'),
  };

  function esc(val) {
    return String(val ?? '')
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;');
  }

  function shortTime(iso) {
    if (!iso) return '';
    const d = new Date(iso);
    if (Number.isNaN(d.getTime())) return String(iso).slice(11, 16);
    const now = new Date();
    const sameDay = d.getFullYear() === now.getFullYear() && d.getMonth() === now.getMonth() && d.getDate() === now.getDate();
    const hh = String(d.getHours()).padStart(2, '0');
    const mm = String(d.getMinutes()).padStart(2, '0');
    if (sameDay) return `${hh}:${mm}`;
    return `${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')} ${hh}:${mm}`;
  }

  function showError(msg) {
    els.globalErrorText.textContent = msg;
    els.globalError.hidden = false;
  }

  function clearError() {
    els.globalError.hidden = true;
  }

  async function api(path, options = {}) {
    const headers = { ...(options.headers || {}) };
    if (options.body !== undefined) {
      headers['Content-Type'] = 'application/json';
    }
    if (options.method && options.method !== 'GET' && state.csrf) {
      headers['X-Telex-CSRF'] = state.csrf;
    }
    const resp = await fetch(path, {
      method: options.method || 'GET',
      headers,
      body: options.body !== undefined ? JSON.stringify(options.body) : undefined,
      credentials: 'same-origin',
    });
    const data = await resp.json().catch(() => ({}));
    if (resp.status === 401 && path !== '/api/login') {
      state.authenticated = false;
      state.csrf = '';
      renderAuthGate();
      throw new Error(data?.error?.message || '需要重新输入管理密码');
    }
    if (!resp.ok) {
      throw new Error(data?.error?.message || `请求失败 (${resp.status})`);
    }
    return data;
  }

  function readUrlHash() {
    const params = new URLSearchParams(location.hash.replace(/^#/, ''));
    const v = params.get('view');
    if (v && els.panels[v]) state.view = v;
    const mb = params.get('mailbox');
    if (mb) state.mailRole = mb;
    const mf = params.get('folder');
    if (mf && FOLDERS.some((f) => f.id === mf)) state.mailFolder = mf;
    state.mailComposeMode = params.get('compose') === '1';
  }

  function writeUrlHash() {
    const params = new URLSearchParams();
    params.set('view', state.view);
    if (state.view === 'mail' && state.mailRole) {
      params.set('mailbox', state.mailRole);
      params.set('folder', state.mailFolder);
      if (state.mailComposeMode) params.set('compose', '1');
    }
    const next = '#' + params.toString();
    if (location.hash !== next) history.replaceState(null, '', next);
  }

  function renderAuthGate() {
    els.authScreen.hidden = state.authenticated;
    els.appShell.hidden = !state.authenticated;
    if (!state.authenticated) {
      els.loginPassword.focus();
    }
  }

  function renderViewChrome() {
    writeUrlHash();
    els.brandDomain.textContent = `@${state.domain}`;
    els.tabs.forEach((tab) => {
      tab.setAttribute('aria-selected', String(tab.dataset.view === state.view));
    });
    Object.entries(els.panels).forEach(([key, panel]) => {
      panel.hidden = state.view !== key;
    });
  }

  function isHumanRole(addr) {
    const roles = state.overview?.roles || [];
    const found = roles.find((r) => r.address === addr);
    return found?.kind === 'human';
  }

  function effectiveMarkSeen() {
    return isHumanRole(state.mailRole) || state.mailMarkSeen;
  }

  // ---- Data loading ----
  async function loadOverview() {
    const ov = await api('/api/overview');
    state.overview = ov;
    state.domain = ov.domain || state.domain;
    const totalUnread = (ov.roles || []).reduce((sum, r) => sum + (r.unread_count || 0), 0);
    els.navUnread.textContent = String(totalUnread);
    els.navRoles.textContent = String((ov.roles || []).length);
    els.navIssues.textContent = ov.doctor_issues > 0 ? String(ov.doctor_issues) : '';

    const roles = ov.roles || [];
    const preferred = roles.find((r) => r.kind === 'human') || roles[0];
    if (!state.mailRole && preferred) {
      state.mailRole = preferred.address;
    } else if (state.mailRole && roles.length > 0 && !roles.some((r) => r.address === state.mailRole)) {
      state.mailRole = preferred.address;
    }

    renderViewChrome();
    renderTower();
  }

  async function loadMailbox(roleAddr) {
    if (!roleAddr) {
      state.mailEntries = { new: [], sent: [] };
      renderMailChrome();
      return;
    }
    const [inboxRes, sentRes] = await Promise.all([
      api(`/api/mailbox?role=${encodeURIComponent(roleAddr)}&folder=new`),
      api(`/api/mailbox?role=${encodeURIComponent(roleAddr)}&folder=sent`),
    ]);
    state.mailEntries = {
      new: inboxRes.messages || [],
      sent: sentRes.messages || [],
    };
    renderMailChrome();
    if (!state.mailComposeMode) {
      const list = filteredMailRows();
      if (list.length > 0) {
        if (!list.some((m) => m.thread_id === state.mailSelectedThreadId)) {
          state.mailSelectedThreadId = list[0].thread_id;
        }
        await loadMailThread(roleAddr, state.mailSelectedThreadId, effectiveMarkSeen());
      } else {
        state.mailSelectedThreadId = null;
        state.mailThreadMessages = [];
        renderMailReading();
      }
    }
  }

  async function loadMailThread(roleAddr, threadId, markSeen) {
    if (!roleAddr || !threadId) {
      state.mailThreadMessages = [];
      renderMailReading();
      return;
    }
    const res = await api(
      `/api/thread?role=${encodeURIComponent(roleAddr)}&thread_id=${encodeURIComponent(threadId)}&mark_seen=${markSeen ? 'true' : 'false'}`
    );
    state.mailThreadMessages = res.messages || [];
    renderMailReading();
    if (markSeen) {
      loadOverview().catch(() => {});
    }
  }

  async function loadRolesList() {
    const res = await api(`/api/roles?all=${state.showArchived ? 'true' : 'false'}`);
    state.rolesList = res.roles || [];
    renderRolesTable();
  }

  async function loadDoctor() {
    const res = await api('/api/doctor');
    state.doctorIssues = res.issues || [];
    renderDoctor();
  }

  async function refreshCurrentView() {
    clearError();
    try {
      await loadOverview();
      if (state.view === 'mail') await loadMailbox(state.mailRole);
      if (state.view === 'roles') await loadRolesList();
      if (state.view === 'diagnostics') await loadDoctor();
    } catch (err) {
      showError(err.message);
    }
  }

  // ---- Control Tower rendering ----
  function renderTower() {
    const ov = state.overview;
    if (!ov) return;

    // Pending approvals
    const pending = ov.pending || [];
    els.pendingStrip.hidden = pending.length === 0;
    els.pendingCount.textContent = String(pending.length);
    els.pendingList.innerHTML = pending.map((p) => `
      <li class="pending-item">
        <div class="pending-item__meta">
          <strong class="mono">${esc(p.role)}</strong>
          <span>${esc(p.harness)}</span>
          <span class="mono muted">${esc(p.session_id)}</span>
          <span>配对码 <strong class="mono">${esc(p.code)}</strong></span>
          <span class="mono muted">截止 ${esc(shortTime(p.expires_at))}</span>
        </div>
        <div class="pending-item__actions">
          <button class="btn btn--sm" type="button" data-approve="${esc(p.code)}">批准</button>
          <button class="btn btn--quiet btn--sm" type="button" data-reject="${esc(p.code)}">拒绝</button>
        </div>
      </li>
    `).join('');

    // Active filter indicator
    const hasFilter = Boolean(state.roleFilter || state.flowFilter);
    els.clearTowerFilter.hidden = !hasFilter;
    els.towerFilterLabel.hidden = !hasFilter;
    if (state.roleFilter) {
      els.towerFilterLabel.textContent = `筛选 ${state.roleFilter}`;
    } else if (state.flowFilter) {
      els.towerFilterLabel.textContent = `筛选 ${state.flowFilter}`;
    }

    // Bucket buttons
    els.bucketBtns.forEach((btn) => {
      btn.setAttribute('aria-pressed', String(btn.dataset.bucket === state.bucket));
    });

    // Threads table
    const threads = (ov.threads || []).filter((t) => {
      if (state.bucket === 'all' && t.bucket === 'closed') return false;
      if (state.bucket !== 'all' && t.bucket !== state.bucket) return false;
      if (state.roleFilter && !(t.participants || []).includes(state.roleFilter)) return false;
      if (state.flowFilter) {
        const [from, to] = state.flowFilter.split('->');
        if (!(t.from === from && t.ball_in_court === to)) return false;
      }
      return true;
    });

    if (threads.length === 0) {
      els.towerThreadsBody.innerHTML = `<tr><td colspan="4" class="empty-block">当前条件下没有线程。</td></tr>`;
    } else {
      els.towerThreadsBody.innerHTML = threads.map((t) => {
        const statusClass = t.blocked ? 'tone-error' : t.bucket === 'attention' ? 'tone-warn' : t.bucket === 'claimed' ? 'tone-accent' : t.bucket === 'closed' ? 'muted' : '';
        return `
          <tr data-clickable="true" data-blocked="${t.blocked}" data-open-thread="${esc(t.thread_id)}" data-open-role="${esc(t.ball_in_court)}">
            <td>
              <span class="row-title">${esc(t.subject)}</span>
              <span class="row-sub">
                <span>${esc(t.intent)}</span>
                <span class="mono">${esc(t.from)}</span>
                ${t.message_count > 1 ? `<span class="num">${t.message_count} 封</span>` : ''}
              </span>
            </td>
            <td class="mono">${esc(t.ball_in_court)}</td>
            <td class="${statusClass}">${esc(t.status_label)}</td>
            <td class="mono muted">${esc(shortTime(t.latest_at))}</td>
          </tr>
        `;
      }).join('');
    }

    // Flows table (scales to any role count)
    const flows = ov.flows || [];
    els.flowsCount.textContent = flows.length ? `${flows.length} 条链路` : '';
    if (flows.length === 0) {
      els.towerFlowsBody.innerHTML = `<tr><td colspan="4" class="empty-block">当前没有未闭环的跨角色流向。</td></tr>`;
    } else {
      els.towerFlowsBody.innerHTML = flows.map((f) => {
        const key = `${f.from}->${f.to}`;
        const blockedText = f.blocked_count > 0 ? ` (${f.blocked_count} 阻塞)` : '';
        return `
          <tr data-clickable="true" data-blocked="${f.blocked_count > 0}" data-selected="${state.flowFilter === key}" data-filter-flow="${esc(key)}">
            <td class="mono">${esc(f.from)}</td>
            <td class="mono">${esc(f.to)}</td>
            <td>${esc(f.latest_intent)}</td>
            <td class="num ${f.blocked_count > 0 ? 'tone-error' : ''}">${f.open_count}${blockedText}</td>
          </tr>
        `;
      }).join('');
    }

    // Roster
    const roles = ov.roles || [];
    const agents = roles.filter((r) => r.kind !== 'human');
    const onlineAgents = agents.filter((r) => Boolean(r.session_id)).length;
    els.rosterSummary.textContent = agents.length ? `${onlineAgents}/${agents.length} agent 在线` : `${roles.length} 角色`;
    if (roles.length === 0) {
      els.towerRoster.innerHTML = `<li class="empty-block">暂无角色，可前往「角色」标签创建。</li>`;
    } else {
      els.towerRoster.innerHTML = roles.map((r) => {
        const human = r.kind === 'human';
        const online = Boolean(r.session_id);
        const stateText = human ? '本人邮箱' : online ? `${r.harness || '已绑定'} ${r.session_id}` : '未绑定会话';
        return `
          <li class="roster__item">
            <button class="roster__btn" type="button" aria-pressed="${state.roleFilter === r.address}" data-filter-role="${esc(r.address)}">
              <div>
                <div>
                  <span class="roster__name">${esc(r.display || r.address.split('@')[0])}</span>
                  <span class="mono muted">${esc(r.address)}</span>
                </div>
                <div class="roster__meta ${!human && !online ? 'tone-error' : ''}">${esc(stateText)}</div>
              </div>
              <div class="roster__nums">
                <div class="${r.unread_count > 0 ? 'tone-accent num' : 'muted num'}">未读 ${r.unread_count}</div>
                ${r.claim_count > 0 ? `<div class="muted num">认领 ${r.claim_count}</div>` : ''}
              </div>
            </button>
            <button class="roster__open" type="button" data-open-mailbox="${esc(r.address)}">邮箱</button>
          </li>
        `;
      }).join('');
    }

    // Activity feed
    const feed = ov.activity || [];
    if (feed.length === 0) {
      els.towerFeed.innerHTML = `<li class="empty-block">暂无动态。</li>`;
    } else {
      els.towerFeed.innerHTML = feed.slice(0, 16).map((ev) => `
        <li class="feed__item">
          <span class="mono muted">${esc(shortTime(ev.at))}</span>
          <div>
            <span class="mono">${esc(ev.actor)}</span>
            <span class="muted">${esc(ev.kind)}</span>
            <div>
              ${ev.thread_id
                ? `<button class="feed__link" type="button" data-open-thread="${esc(ev.thread_id)}" data-open-role="${esc(ev.role || ev.actor)}">${esc(ev.summary)}</button>`
                : `<span>${esc(ev.summary)}</span>`}
            </div>
          </div>
        </li>
      `).join('');
    }
  }

  // ---- Mail UI rendering ----
  function mailRowsForFolder(folder) {
    const inbox = state.mailEntries.new || [];
    const sent = state.mailEntries.sent || [];
    if (folder === 'inbox') return inbox.filter((m) => !m.expired);
    if (folder === 'unread') return inbox.filter((m) => m.unread);
    if (folder === 'sent') return sent;
    // all: deduplicate by message_id across new + sent, including expired
    const seen = new Set();
    const merged = [];
    for (const m of [...inbox, ...sent]) {
      if (seen.add(m.message_id)) merged.push(m);
    }
    merged.sort((a, b) => String(b.created_at).localeCompare(String(a.created_at)));
    return merged;
  }

  function filteredMailRows() {
    const q = state.mailSearch.trim().toLowerCase();
    const rows = mailRowsForFolder(state.mailFolder).filter((m) => {
      if (state.mailIntent !== 'all' && m.intent !== state.mailIntent) return false;
      if (!q) return true;
      return (
        m.subject.toLowerCase().includes(q) ||
        m.from.toLowerCase().includes(q) ||
        (m.to || []).some((a) => a.toLowerCase().includes(q)) ||
        m.thread_id.toLowerCase().includes(q)
      );
    });
    // Collapse multiple messages in same thread to newest row per thread
    const seenThreads = new Set();
    const out = [];
    for (const m of rows) {
      if (seenThreads.has(m.thread_id)) continue;
      seenThreads.add(m.thread_id);
      out.push(m);
    }
    return out;
  }

  function renderMailChrome() {
    const roles = state.overview?.roles || [];
    els.mailRoleSelect.innerHTML = roles.map((r) =>
      `<option value="${esc(r.address)}">${esc(r.address)}${r.kind === 'human' ? ' (本人)' : r.display ? ` (${esc(r.display)})` : ''}</option>`
    ).join('');
    if (state.mailRole) els.mailRoleSelect.value = state.mailRole;

    els.mailFolders.innerHTML = FOLDERS.map((f) => {
      const count = mailRowsForFolder(f.id).length;
      return `
        <li class="folder-item">
          <button class="folder-btn" type="button" data-mail-folder="${esc(f.id)}" ${!state.mailComposeMode && state.mailFolder === f.id ? 'aria-current="page"' : ''}>
            <span>${esc(f.label)}</span>
            <span class="mono muted">${count}</span>
          </button>
        </li>
      `;
    }).join('');

    els.mailRoleQuick.innerHTML = roles.map((r) => `
      <li>
        <button class="mail-role-quick__btn" type="button" data-switch-mailbox="${esc(r.address)}" aria-pressed="${state.mailRole === r.address}">
          <span class="mono">${esc(r.address)}</span>
          <span class="mono ${r.unread_count > 0 ? 'tone-accent' : 'muted'}">${r.unread_count > 0 ? r.unread_count : r.kind === 'human' ? '本人' : r.session_id ? '在线' : '离线'}</span>
        </button>
      </li>
    `).join('');

    const list = filteredMailRows();
    if (list.length === 0) {
      els.mailList.innerHTML = `<li class="empty-block" style="padding: var(--space-md);">没有邮件。</li>`;
    } else {
      els.mailList.innerHTML = list.map((m) => {
        const peer = state.mailFolder === 'sent' ? `-> ${(m.to || []).join(', ')}` : m.from;
        const sentSeen = state.mailFolder === 'sent' && (m.recipients || []).length
          ? `已读 ${m.recipients.filter((r) => r.seen_at).length}/${m.recipients.length}`
          : '';
        return `
          <li class="mail-row">
            <button class="mail-row__btn" type="button" data-select-thread="${esc(m.thread_id)}" aria-selected="${!state.mailComposeMode && state.mailSelectedThreadId === m.thread_id}" data-unread="${m.unread}">
              <div class="mail-row__top">
                <span class="mail-row__peer">${esc(peer)}</span>
                <span class="mono muted">${esc(shortTime(m.created_at))}</span>
              </div>
              <div class="mail-row__subject">${esc(m.subject)}</div>
              <div class="mail-row__foot">
                <span>${esc(m.intent)}${m.expired ? ' (已过期)' : ''}</span>
                <span class="mono">${esc(sentSeen || (m.acked ? '已回执' : m.seen ? '已读' : m.unread ? '未读' : ''))}</span>
              </div>
            </button>
          </li>
        `;
      }).join('');
    }

    els.mailComposePane.hidden = !state.mailComposeMode;
    els.mailReadingPane.hidden = state.mailComposeMode;
    if (state.mailComposeMode) renderComposeForm();
  }

  function renderMailReading() {
    const humanSelf = isHumanRole(state.mailRole);
    els.mailMarkSeenWrap.hidden = humanSelf;
    els.mailMarkSeen.checked = state.mailMarkSeen;
    const msgs = state.mailThreadMessages || [];
    if (msgs.length === 0) {
      els.mailReadingTitle.textContent = '选择邮件';
      els.mailReadingMeta.innerHTML = '';
      els.mailAckBtn.hidden = true;
      els.mailReadingMessages.innerHTML = `<p class="empty-block">在左侧选择一封邮件，或点击「写新邮件」。</p>`;
      els.mailReplyWrap.hidden = true;
      return;
    }

    const latest = msgs[msgs.length - 1];
    const latestEnv = latest.envelope;
    els.mailReadingTitle.textContent = latestEnv.subject;
    els.mailReadingMeta.innerHTML = `
      <span class="mono">thread ${esc(latestEnv.thread_id)}</span>
      <span>${msgs.length} 封</span>
      <span>${humanSelf ? '本人邮箱' : state.mailMarkSeen ? '已开启 --mark-seen' : '只读代看'}</span>
    `;

    const canAck = latest.folder === 'new' && !latest.acked;
    els.mailAckBtn.hidden = !canAck;
    els.mailAckBtn.dataset.ackId = latestEnv.message_id;

    els.mailReadingMessages.innerHTML = msgs.map((m) => {
      const env = m.envelope;
      const fromAddr = env.from?.address || '';
      const toList = env.to || [];
      const ccList = env.cc || [];
      const bccList = env.bcc || [];
      const rcpts = m.recipients || [];
      const claimed = m.claimed_by || [];
      return `
        <article class="msg-entry">
          <div class="msg-entry__head">
            <strong class="mono">${esc(fromAddr)}</strong>
            <span class="mono muted">${esc(shortTime(env.created_at))}</span>
          </div>
          <dl class="msg-entry__routing">
            <dt>To</dt><dd class="mono">${esc(toList.join(', '))}</dd>
            ${ccList.length ? `<dt>Cc</dt><dd class="mono">${esc(ccList.join(', '))}</dd>` : ''}
            ${bccList.length ? `<dt>Bcc</dt><dd class="mono">${esc(bccList.join(', '))}</dd>` : ''}
            <dt>Intent</dt><dd>${esc(env.intent)}${env.reply_expected ? '，期待回复' : ''}${claimed.length ? `，已认领 ${esc(claimed.join(', '))}` : ''}</dd>
            <dt>ID</dt><dd class="mono">${esc(env.message_id)}</dd>
          </dl>
          <div class="msg-entry__prose">${esc(m.body)}</div>
          ${env.payload ? `
            <details class="msg-entry__details">
              <summary>结构化 payload (JSON)</summary>
              <pre class="msg-entry__code">${esc(JSON.stringify(env.payload, null, 2))}</pre>
            </details>
          ` : ''}
          ${rcpts.length ? `
            <table class="receipt-table" aria-label="投递与回执状态">
              <thead>
                <tr><th scope="col">收件人</th><th scope="col">投递</th><th scope="col">已读</th><th scope="col">回执</th></tr>
              </thead>
              <tbody>
                ${rcpts.map((r) => `
                  <tr>
                    <td class="mono">${esc(r.address)}</td>
                    <td>${r.delivered ? '已投递' : '未投递'}</td>
                    <td class="mono">${esc(r.seen_at ? shortTime(r.seen_at) : '未读')}</td>
                    <td class="mono">${esc(r.acked_at ? shortTime(r.acked_at) : '未回执')}</td>
                  </tr>
                `).join('')}
              </tbody>
            </table>
          ` : ''}
        </article>
      `;
    }).join('');

    // Inline reply setup
    const roles = state.overview?.roles || [];
    els.replyFrom.innerHTML = roles.map((r) =>
      `<option value="${esc(r.address)}">${esc(r.address)}</option>`
    ).join('');
    els.replyFrom.value = state.mailRole;
    updateReplyTargets();
    els.mailReplyWrap.hidden = false;
  }

  function computeReplyTargets() {
    const msgs = state.mailThreadMessages || [];
    if (msgs.length === 0) return { to: [], cc: [], parent: null };
    const latest = msgs[msgs.length - 1].envelope;
    const sender = els.replyFrom.value || state.mailRole;
    if (state.mailReplyAll) {
      const toSet = [];
      for (const a of [latest.from.address, ...(latest.to || [])]) {
        if (a !== sender && !toSet.includes(a)) toSet.push(a);
      }
      const ccSet = [];
      for (const a of latest.cc || []) {
        if (a !== sender && !toSet.includes(a) && !ccSet.includes(a)) ccSet.push(a);
      }
      return { to: toSet, cc: ccSet, parent: latest };
    }
    const target = latest.from.address === sender ? (latest.to || []) : [latest.from.address];
    return { to: target, cc: [], parent: latest };
  }

  function updateReplyTargets() {
    const { to, cc } = computeReplyTargets();
    els.replyAllToggle.setAttribute('aria-pressed', String(state.mailReplyAll));
    const parts = [];
    if (to.length) parts.push(`To: ${to.join(', ')}`);
    if (cc.length) parts.push(`Cc: ${cc.join(', ')}`);
    els.replyTargets.textContent = parts.join('  ');
  }

  function renderComposeForm() {
    const roles = state.overview?.roles || [];
    els.composeFrom.innerHTML = roles.map((r) =>
      `<option value="${esc(r.address)}">${esc(r.address)}</option>`
    ).join('');
    if (state.mailRole) els.composeFrom.value = state.mailRole;

    const from = els.composeFrom.value;
    const candidates = roles.filter((r) => r.address !== from);
    state.composeTo = state.composeTo.filter((a) => candidates.some((c) => c.address === a));
    els.composeToPicker.innerHTML = candidates.map((r) => `
      <button class="recip-toggle" type="button" data-toggle-to="${esc(r.address)}" aria-pressed="${state.composeTo.includes(r.address)}">
        ${esc(r.address)}${r.kind === 'human' ? ' (本人)' : r.session_id ? '' : ' (离线)'}
      </button>
    `).join('');
    const intent = els.composeIntent.value;
    els.composeDerived.textContent = `reply_expected = ${INTENT_REPLY[intent] ? 'true' : 'false'}`;
  }

  // ---- Roles & Diagnostics ----
  function renderRolesTable() {
    if (state.rolesList.length === 0) {
      els.rolesBody.innerHTML = `<tr><td colspan="4" class="empty-block">暂无角色。</td></tr>`;
      return;
    }
    els.rolesBody.innerHTML = state.rolesList.map((r) => {
      const archived = Boolean(r.deleted_at);
      const human = r.kind === 'human';
      const online = Boolean(r.session_id);
      return `
        <tr>
          <td>
            <span class="row-title">${esc(r.display || r.address.split('@')[0])}</span>
            <span class="mono muted">${esc(r.address)}</span>
          </td>
          <td class="mono">${human ? '人类邮箱（不可绑给 agent）' : online ? `${esc(r.harness || '')} ${esc(r.session_id)}` : '无'}</td>
          <td class="${archived ? 'muted' : human ? 'tone-accent' : online ? 'tone-ok' : 'tone-error'}">${archived ? '已归档' : human ? '本人' : online ? '在线' : '离线'}</td>
          <td>
            ${archived ? `
              <button class="btn btn--quiet btn--sm" type="button" data-role-restore="${esc(r.address)}">恢复</button>
              <button class="btn btn--danger btn--sm" type="button" data-role-purge="${esc(r.address)}">永久清理</button>
            ` : `
              <button class="btn btn--quiet btn--sm" type="button" data-open-mailbox="${esc(r.address)}">邮箱</button>
              <button class="btn btn--quiet btn--sm" type="button" data-role-rename="${esc(r.address)}" data-current-display="${esc(r.display || '')}">改名</button>
              ${human ? '' : `<button class="btn btn--quiet btn--sm" type="button" data-role-assign="${esc(r.address)}">指派会话</button>`}
              <button class="btn btn--danger btn--sm" type="button" data-role-delete="${esc(r.address)}">归档</button>
            `}
          </td>
        </tr>
      `;
    }).join('');
  }

  function renderDoctor() {
    if (state.doctorIssues.length === 0) {
      els.doctorBody.innerHTML = `<tr><td colspan="3" class="tone-ok">未发现异常。</td></tr>`;
      return;
    }
    els.doctorBody.innerHTML = state.doctorIssues.map((i) => `
      <tr>
        <td class="mono tone-warn">${esc(i.code)}</td>
        <td>${esc(i.message)}</td>
        <td class="mono muted">${esc(i.path)}</td>
      </tr>
    `).join('');
  }

  function parseCsvAddresses(raw) {
    return raw.split(',').map((s) => s.trim()).filter(Boolean);
  }

  // ---- Events ----
  els.loginForm.addEventListener('submit', async (e) => {
    e.preventDefault();
    const password = els.loginPassword.value;
    if (!password) {
      els.loginPassword.setAttribute('aria-invalid', 'true');
      els.loginHelp.dataset.error = 'true';
      els.loginHelp.textContent = '请输入管理密码。';
      els.loginPassword.focus();
      return;
    }
    els.loginSubmit.setAttribute('aria-busy', 'true');
    els.loginSubmit.disabled = true;
    els.loginHelp.dataset.error = 'false';
    els.loginHelp.textContent = '正在校验…';
    try {
      const res = await api('/api/login', { method: 'POST', body: { password } });
      state.authenticated = true;
      state.csrf = res.csrf_token || '';
      state.domain = res.domain || 'local';
      els.loginPassword.value = '';
      els.loginHelp.textContent = '';
      renderAuthGate();
      await refreshCurrentView();
    } catch (err) {
      els.loginPassword.setAttribute('aria-invalid', 'true');
      els.loginHelp.dataset.error = 'true';
      els.loginHelp.textContent = err.message;
      els.loginPassword.focus();
    } finally {
      els.loginSubmit.removeAttribute('aria-busy');
      els.loginSubmit.disabled = false;
    }
  });

  els.logoutBtn.addEventListener('click', async () => {
    try {
      await api('/api/logout', { method: 'POST' });
    } catch (_) {
      // ignore
    }
    state.authenticated = false;
    state.csrf = '';
    renderAuthGate();
  });

  els.refreshBtn.addEventListener('click', () => refreshCurrentView());
  els.dismissError.addEventListener('click', clearError);

  els.tabs.forEach((tab) => {
    tab.addEventListener('click', async () => {
      state.view = tab.dataset.view;
      if (state.view === 'mail') state.mailComposeMode = false;
      renderViewChrome();
      await refreshCurrentView();
    });
  });

  els.openCompose.addEventListener('click', async () => {
    state.view = 'mail';
    state.mailComposeMode = true;
    renderViewChrome();
    if (!state.overview) await loadOverview();
    renderMailChrome();
    els.composeSubject.focus();
  });

  els.mailNewBtn.addEventListener('click', () => {
    state.mailComposeMode = true;
    writeUrlHash();
    renderMailChrome();
    els.composeSubject.focus();
  });

  els.composeCancel.addEventListener('click', async () => {
    state.mailComposeMode = false;
    writeUrlHash();
    renderMailChrome();
    await loadMailbox(state.mailRole);
  });

  els.bucketBtns.forEach((btn) => {
    btn.addEventListener('click', () => {
      state.bucket = btn.dataset.bucket;
      renderTower();
    });
  });

  els.clearTowerFilter.addEventListener('click', () => {
    state.roleFilter = null;
    state.flowFilter = null;
    renderTower();
  });

  els.mailRoleSelect.addEventListener('change', async () => {
    state.mailRole = els.mailRoleSelect.value;
    state.mailMarkSeen = false;
    writeUrlHash();
    await loadMailbox(state.mailRole);
  });

  els.mailSearch.addEventListener('input', () => {
    state.mailSearch = els.mailSearch.value;
    renderMailChrome();
  });

  els.mailIntent.addEventListener('change', () => {
    state.mailIntent = els.mailIntent.value;
    renderMailChrome();
  });

  els.mailMarkSeen.addEventListener('change', async () => {
    state.mailMarkSeen = els.mailMarkSeen.checked;
    if (state.mailSelectedThreadId) {
      await loadMailThread(state.mailRole, state.mailSelectedThreadId, effectiveMarkSeen());
    }
  });

  els.mailAckBtn.addEventListener('click', async () => {
    const id = els.mailAckBtn.dataset.ackId;
    if (!id) return;
    try {
      await api('/api/ack', { method: 'POST', body: { role: state.mailRole, message_id: id } });
      await refreshCurrentView();
    } catch (err) {
      showError(err.message);
    }
  });

  els.replyFrom.addEventListener('change', updateReplyTargets);
  els.replyAllToggle.addEventListener('click', () => {
    state.mailReplyAll = !state.mailReplyAll;
    updateReplyTargets();
  });

  els.composeFrom.addEventListener('change', () => {
    state.mailRole = els.composeFrom.value;
    renderComposeForm();
  });
  els.composeIntent.addEventListener('change', renderComposeForm);

  els.mailReplyForm.addEventListener('submit', async (e) => {
    e.preventDefault();
    const body = els.replyBody.value.trim();
    if (!body) {
      els.replyBody.setAttribute('aria-invalid', 'true');
      els.replyHelp.dataset.error = 'true';
      els.replyHelp.textContent = '请填写回复正文。';
      els.replyBody.focus();
      return;
    }
    const { to, cc, parent } = computeReplyTargets();
    if (!parent || to.length === 0) {
      els.replyHelp.dataset.error = 'true';
      els.replyHelp.textContent = '无法确定回复收件人。';
      return;
    }
    const subject = parent.subject.startsWith('Re: ') ? parent.subject : `Re: ${parent.subject}`;
    els.replySubmit.disabled = true;
    els.replySubmit.setAttribute('aria-busy', 'true');
    els.replyHelp.dataset.error = 'false';
    els.replyHelp.textContent = '发送中…';
    try {
      await api('/api/send', {
        method: 'POST',
        body: {
          from: els.replyFrom.value,
          to,
          cc,
          subject,
          body,
          intent: els.replyIntent.value,
          markdown: true,
          in_reply_to: parent.message_id,
        },
      });
      els.replyBody.value = '';
      els.replyBody.removeAttribute('aria-invalid');
      els.replyHelp.textContent = '';
      await refreshCurrentView();
    } catch (err) {
      els.replyHelp.dataset.error = 'true';
      els.replyHelp.textContent = err.message;
    } finally {
      els.replySubmit.disabled = false;
      els.replySubmit.removeAttribute('aria-busy');
    }
  });

  els.composeForm.addEventListener('submit', async (e) => {
    e.preventDefault();
    if (state.composeTo.length === 0) {
      els.composeHelp.dataset.error = 'true';
      els.composeHelp.textContent = '请至少选择一个收件人。';
      return;
    }
    const subject = els.composeSubject.value.trim();
    const body = els.composeBody.value.trim();
    if (!subject || !body) {
      els.composeSubject.setAttribute('aria-invalid', String(!subject));
      els.composeBody.setAttribute('aria-invalid', String(!body));
      els.composeHelp.dataset.error = 'true';
      els.composeHelp.textContent = '主题与正文为必填项。';
      return;
    }
    let payload = null;
    const rawPayload = els.composePayload.value.trim();
    if (rawPayload) {
      try {
        const parsed = JSON.parse(rawPayload);
        if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) {
          throw new Error('payload 必须是 JSON 对象');
        }
        payload = parsed;
      } catch (err) {
        els.composePayload.setAttribute('aria-invalid', 'true');
        els.composeHelp.dataset.error = 'true';
        els.composeHelp.textContent = `payload 格式错误：${err.message}`;
        els.composePayload.focus();
        return;
      }
    }
    els.composeSubmit.disabled = true;
    els.composeSubmit.setAttribute('aria-busy', 'true');
    els.composeHelp.dataset.error = 'false';
    els.composeHelp.textContent = '发送中…';
    try {
      const res = await api('/api/send', {
        method: 'POST',
        body: {
          from: els.composeFrom.value,
          to: state.composeTo,
          cc: parseCsvAddresses(els.composeCc.value),
          bcc: parseCsvAddresses(els.composeBcc.value),
          subject,
          body,
          intent: els.composeIntent.value,
          markdown: els.composeMarkdown.checked,
          payload,
        },
      });
      els.composeSubject.value = '';
      els.composeBody.value = '';
      els.composePayload.value = '';
      els.composeCc.value = '';
      els.composeBcc.value = '';
      els.composeHelp.textContent = '';
      state.mailComposeMode = false;
      state.mailFolder = 'sent';
      state.mailSelectedThreadId = res.message_id || null;
      await refreshCurrentView();
    } catch (err) {
      els.composeHelp.dataset.error = 'true';
      els.composeHelp.textContent = err.message;
    } finally {
      els.composeSubmit.disabled = false;
      els.composeSubmit.removeAttribute('aria-busy');
    }
  });

  els.rolesShowArchived.addEventListener('change', async () => {
    state.showArchived = els.rolesShowArchived.checked;
    await loadRolesList();
  });

  els.roleAddForm.addEventListener('submit', async (e) => {
    e.preventDefault();
    const address = els.newRoleAddr.value.trim();
    const display = els.newRoleDisplay.value.trim();
    const kind = els.newRoleHuman.checked ? 'human' : 'agent';
    if (!address) {
      els.newRoleAddr.setAttribute('aria-invalid', 'true');
      els.roleAddHelp.dataset.error = 'true';
      els.roleAddHelp.textContent = '请填写角色地址。';
      return;
    }
    try {
      await api('/api/role/add', { method: 'POST', body: { address, display: display || null, kind } });
      els.newRoleAddr.value = '';
      els.newRoleDisplay.value = '';
      els.newRoleHuman.checked = false;
      els.newRoleAddr.removeAttribute('aria-invalid');
      els.roleAddHelp.dataset.error = 'false';
      els.roleAddHelp.textContent = '';
      await refreshCurrentView();
    } catch (err) {
      els.roleAddHelp.dataset.error = 'true';
      els.roleAddHelp.textContent = err.message;
    }
  });

  els.rebuildIndexBtn.addEventListener('click', async () => {
    els.rebuildIndexBtn.disabled = true;
    els.diagHelp.dataset.error = 'false';
    els.diagHelp.textContent = '正在重建…';
    try {
      const res = await api('/api/index/rebuild', { method: 'POST' });
      els.diagHelp.textContent = `索引已重建：${JSON.stringify(res)}`;
      await refreshCurrentView();
    } catch (err) {
      els.diagHelp.dataset.error = 'true';
      els.diagHelp.textContent = err.message;
    } finally {
      els.rebuildIndexBtn.disabled = false;
    }
  });

  // Delegated clicks
  document.addEventListener('click', async (e) => {
    const approveBtn = e.target.closest('[data-approve]');
    if (approveBtn) {
      try {
        await api('/api/approve', { method: 'POST', body: { code: approveBtn.dataset.approve } });
        await refreshCurrentView();
      } catch (err) { showError(err.message); }
      return;
    }

    const rejectBtn = e.target.closest('[data-reject]');
    if (rejectBtn) {
      try {
        await api('/api/reject', { method: 'POST', body: { code: rejectBtn.dataset.reject } });
        await refreshCurrentView();
      } catch (err) { showError(err.message); }
      return;
    }

    const openThread = e.target.closest('[data-open-thread]');
    if (openThread) {
      state.view = 'mail';
      state.mailComposeMode = false;
      state.mailRole = openThread.dataset.openRole || state.mailRole;
      state.mailFolder = 'all';
      state.mailSelectedThreadId = openThread.dataset.openThread;
      state.mailMarkSeen = false;
      renderViewChrome();
      await loadMailbox(state.mailRole);
      return;
    }

    const openMailbox = e.target.closest('[data-open-mailbox]');
    if (openMailbox) {
      state.view = 'mail';
      state.mailComposeMode = false;
      state.mailRole = openMailbox.dataset.openMailbox;
      state.mailFolder = 'inbox';
      state.mailMarkSeen = false;
      renderViewChrome();
      await loadMailbox(state.mailRole);
      return;
    }

    const switchMb = e.target.closest('[data-switch-mailbox]');
    if (switchMb) {
      state.mailRole = switchMb.dataset.switchMailbox;
      state.mailMarkSeen = false;
      writeUrlHash();
      await loadMailbox(state.mailRole);
      return;
    }

    const folderBtn = e.target.closest('[data-mail-folder]');
    if (folderBtn) {
      state.mailFolder = folderBtn.dataset.mailFolder;
      state.mailComposeMode = false;
      writeUrlHash();
      renderMailChrome();
      const list = filteredMailRows();
      state.mailSelectedThreadId = list[0]?.thread_id || null;
      await loadMailThread(state.mailRole, state.mailSelectedThreadId, effectiveMarkSeen());
      return;
    }

    const selectThread = e.target.closest('[data-select-thread]');
    if (selectThread) {
      state.mailSelectedThreadId = selectThread.dataset.selectThread;
      state.mailComposeMode = false;
      renderMailChrome();
      await loadMailThread(state.mailRole, state.mailSelectedThreadId, effectiveMarkSeen());
      return;
    }

    const toggleTo = e.target.closest('[data-toggle-to]');
    if (toggleTo) {
      const addr = toggleTo.dataset.toggleTo;
      state.composeTo = state.composeTo.includes(addr)
        ? state.composeTo.filter((a) => a !== addr)
        : [...state.composeTo, addr];
      renderComposeForm();
      return;
    }

    const filterRole = e.target.closest('[data-filter-role]');
    if (filterRole) {
      const addr = filterRole.dataset.filterRole;
      state.roleFilter = state.roleFilter === addr ? null : addr;
      state.flowFilter = null;
      renderTower();
      return;
    }

    const filterFlow = e.target.closest('[data-filter-flow]');
    if (filterFlow) {
      const key = filterFlow.dataset.filterFlow;
      state.flowFilter = state.flowFilter === key ? null : key;
      state.roleFilter = null;
      renderTower();
      return;
    }

    const renameBtn = e.target.closest('[data-role-rename]');
    if (renameBtn) {
      const role = renameBtn.dataset.roleRename;
      const next = window.prompt(`修改 ${role} 的显示名：`, renameBtn.dataset.currentDisplay || '');
      if (next === null || !next.trim()) return;
      try {
        await api('/api/role/update', { method: 'POST', body: { role, display: next.trim() } });
        await refreshCurrentView();
      } catch (err) { showError(err.message); }
      return;
    }

    const assignBtn = e.target.closest('[data-role-assign]');
    if (assignBtn) {
      const role = assignBtn.dataset.roleAssign;
      const sessionId = window.prompt(`将哪个 session_id 直接绑定到 ${role}？`);
      if (!sessionId || !sessionId.trim()) return;
      const harness = window.prompt('所属 harness（如 claude / codex / agy / dsh）：', 'manual') || 'manual';
      try {
        await api('/api/assign', { method: 'POST', body: { role, session_id: sessionId.trim(), harness: harness.trim() } });
        await refreshCurrentView();
      } catch (err) { showError(err.message); }
      return;
    }

    const delBtn = e.target.closest('[data-role-delete]');
    if (delBtn) {
      const role = delBtn.dataset.roleDelete;
      try {
        await api('/api/role/delete', { method: 'POST', body: { role } });
        await refreshCurrentView();
      } catch (err) { showError(err.message); }
      return;
    }

    const restoreBtn = e.target.closest('[data-role-restore]');
    if (restoreBtn) {
      const role = restoreBtn.dataset.roleRestore;
      try {
        await api('/api/role/restore', { method: 'POST', body: { role } });
        await refreshCurrentView();
      } catch (err) { showError(err.message); }
      return;
    }

    const purgeBtn = e.target.closest('[data-role-purge]');
    if (purgeBtn) {
      const role = purgeBtn.dataset.rolePurge;
      const typed = window.prompt(`永久清理将删除 ${role} 的全部邮件与记录且不可恢复。请输入完整地址确认：`);
      if (typed !== role) return;
      try {
        await api('/api/role/purge', { method: 'POST', body: { role } });
        await refreshCurrentView();
      } catch (err) { showError(err.message); }
    }
  });

  // Quiet background poll every 5s when visible and not editing a form
  setInterval(() => {
    if (!state.authenticated || document.hidden) return;
    if (state.view === 'tower') {
      loadOverview().catch(() => {});
    }
  }, 5000);

  async function boot() {
    readUrlHash();
    try {
      const sess = await api('/api/session');
      els.authVersion.textContent = sess.version ? `v${sess.version}` : '';
      state.authenticated = Boolean(sess.authenticated);
      state.csrf = sess.csrf_token || '';
      if (sess.domain) state.domain = sess.domain;
    } catch (_) {
      state.authenticated = false;
    }
    renderAuthGate();
    if (state.authenticated) {
      await refreshCurrentView();
    }
  }

  boot();
})();
