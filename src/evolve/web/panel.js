'use strict';

const TOUR_DISMISSED_KEY = 'selfware.panel.tour.dismissed.v1';

const state = {
    sessionToken: null,
    activeTab: 'engines',
    engineStatus: null,
    stateMachine: null,
    selectedStateId: 'U_START',
    projectsData: null,
    approvalsData: null,
    agentsData: null,
    tourStep: 0,
    tourOpen: false,
};

const TOUR_STEPS = [
    {
        title: '1. Measured Hardware Fit & Exact Byte Math',
        tab: 'engines',
        targetId: 'card-hardware-fit',
        body: 'Selfware calculates model fit with exact Weight + Recurrent + KV + Scratch bytes and checks the 4,096 MiB free-disk reserve. Simulated profiles always show a "simulated: true" badge so they never masquerade as host measurements.',
        tip: 'Click "Try It" to run an exact fit calculation for the selected model & context window.',
        tryAction: async () => { await runFitCheck(); },
    },
    {
        title: '2. 20-Honeypot Model Safety & Safe .gguf Import',
        tab: 'engines',
        targetId: 'card-honeypot-audit',
        body: 'Before trusting any local or remote model, run the 20-Honeypot & 8-axis behavior gate. Local .gguf imports reject symlinks, ".." traversal, and low-disk mounts.',
        tip: 'Look at the Honeypot Audit card to verify any endpoint or cached GGUF.',
        tryAction: async () => { document.getElementById('audit-model-input')?.focus(); },
    },
    {
        title: '3. Always-On FG-270M Monitor & Offline Fallback',
        tab: 'engines',
        targetId: 'card-offline-monitor',
        body: 'FunctionGemma 270M runs as a lightweight (<300 MiB RSS) background monitor and automatic zero-internet fallback (0 outbound network bytes). When connectivity returns, Restore Primary (T122) re-verifies your main endpoint.',
        tip: 'Use "Enable Offline FG-270M Fallback" anytime you want air-gapped local neural inference.',
        tryAction: async () => { await refreshEngineStatus(); },
    },
    {
        title: '4. 51-State / 124-Transition State Machine Inspector',
        tab: 'engines',
        targetId: 'card-state-machine',
        body: 'Every failure, stall, or recovery path maps to one of 51 states and 124 transitions (T01..T124), complete with 5 remediation strategies and resource recommendations.',
        tip: 'Click "Try It" to inspect state F_ENGINE_MIDTASK_CRASH_FROST and its self-heal strategy.',
        tryAction: async () => {
            state.selectedStateId = 'F_ENGINE_MIDTASK_CRASH_FROST';
            renderStateMachineDetail();
        },
    },
    {
        title: '5. Phi Fleet, Re-route Tier, Approvals & Sovereign Device Mesh',
        tab: 'fleet',
        targetId: 'card-device-mesh',
        body: 'Spawn, steer, pause, resume, abort, or Re-route Tier (Reflex/Fast/Deep) on supervised subagents, spawn targeted Verifiers on caveats, resolve R4 approvals, or pair mobile companions via "selfware mobile pair --qr" (Ed25519 + TOTP, zero cloud).',
        tip: 'Click "Try It" to poll live subagents and pending R4 approvals.',
        tryAction: async () => { await Promise.all([refreshAgents(), refreshApprovals()]); },
    },
    {
        title: '6. Honest 4-State Progress, Empirical ETA & Phi Policy',
        tab: 'projects',
        targetId: 'card-project-progress',
        body: 'Progress splits Verified % from Caveated %, In Flight %, and Blocked %. Empirical ETA stays "unmeasured" until at least 1 task passes Definition of Done. Tune timeboxes (50%/80%) and tier routing in [phi.policy].',
        tip: 'Click "Try It" to refresh projects and policy settings.',
        tryAction: async () => { await Promise.all([refreshProjects(), refreshPolicy()]); },
    },
];

const $ = (id) => document.getElementById(id);

function showToast(msg) {
    const el = $('panel-toast');
    if (!el) return;
    el.textContent = msg;
    el.classList.remove('hidden');
    window.clearTimeout(showToast._timer);
    showToast._timer = window.setTimeout(() => el.classList.add('hidden'), 3200);
}

async function apiRequest(url, options = {}, retried = false) {
    const headers = { Accept: 'application/json', ...(options.headers || {}) };
    if (state.sessionToken) {
        headers['x-selfware-session'] = state.sessionToken;
    }
    const init = { method: options.method || 'GET', headers };
    if (Object.prototype.hasOwnProperty.call(options, 'body')) {
        headers['Content-Type'] = 'application/json';
        init.body = JSON.stringify(options.body);
    }
    const resp = await fetch(url, init);
    if (resp.status === 401 && !retried && url !== '/api/workspace') {
        await bootstrapSession();
        return apiRequest(url, options, true);
    }
    const text = await resp.text();
    let payload = null;
    if (text) {
        try { payload = JSON.parse(text); } catch (_) { payload = { raw: text }; }
    }
    if (!resp.ok) {
        const msg = payload?.error || payload?.detail || `HTTP ${resp.status}`;
        throw new Error(msg);
    }
    return payload;
}

async function bootstrapSession() {
    const ws = await apiRequest('/api/workspace');
    state.sessionToken = ws?.session_token || ws?.sessionToken || null;
    const badge = $('session-badge');
    if (badge) {
        badge.textContent = state.sessionToken ? 'Session Ready' : 'No Session';
        badge.className = `status-badge ${state.sessionToken ? 'ok' : 'danger'}`;
    }
    return ws;
}

function switchTab(tabName) {
    state.activeTab = tabName;
    document.querySelectorAll('.panel-tab').forEach((btn) => {
        const active = btn.dataset.tab === tabName;
        btn.classList.toggle('active', active);
        btn.setAttribute('aria-selected', active ? 'true' : 'false');
    });
    document.querySelectorAll('.tab-view').forEach((sec) => {
        sec.classList.toggle('hidden', sec.id !== `tab-${tabName}`);
        sec.classList.toggle('active', sec.id === `tab-${tabName}`);
    });
}

function addMetric(container, label, value) {
    const box = document.createElement('div');
    box.className = 'metric';
    const l = document.createElement('span');
    l.className = 'metric-label';
    l.textContent = label;
    const v = document.createElement('strong');
    v.className = 'metric-val';
    v.textContent = String(value);
    box.append(l, v);
    container.append(box);
}

async function refreshEngineStatus() {
    const data = await apiRequest('/api/engine/status');
    state.engineStatus = data;
    const hw = data.hardware || {};
    const mem = data.memory || {};
    const disk = data.disk || {};
    const eng = data.engine || {};
    const off = data.offline_fallback || {};

    const simBadge = $('hw-sim-badge');
    if (simBadge) {
        simBadge.textContent = data.simulated ? 'Simulated (simulated: true)' : 'Measured Host';
        simBadge.className = `status-badge ${data.simulated ? 'warn' : 'ok'}`;
    }

    const airgapBadge = $('airgap-badge');
    if (airgapBadge) {
        airgapBadge.textContent = eng.air_gap ? 'Air-Gap (0 outbound)' : 'Network Allowed';
        airgapBadge.className = `status-badge ${eng.air_gap ? 'warn' : 'neutral'}`;
    }

    const summary = $('engine-status-summary');
    if (summary) {
        summary.replaceChildren();
        addMetric(summary, 'CPU / Arch', `${hw.cpu_brand || 'unknown'} (${hw.arch || '-'})`);
        addMetric(summary, 'System RAM Avail / Total', `${mem.system_available_mb ?? 0} / ${mem.system_total_mb ?? 0} MiB`);
        addMetric(summary, 'Process RSS', `${mem.combined_rss_mb ?? 0} MiB`);
        addMetric(summary, 'Free Disk (boot_dir)', disk.measured ? `${disk.free_mb} MiB` : 'unmeasured');
        addMetric(summary, 'Active Engine', `${eng.kind_label || 'unknown'} (${eng.model || '-'})`);
        addMetric(summary, 'Monitor Mode', data.monitor?.active ? 'Active (<=300 MiB)' : 'Idle');
    }

    const cachedList = $('cached-models-list');
    if (cachedList) {
        cachedList.replaceChildren();
        const items = data.cached_models || [];
        if (!items.length) {
            const li = document.createElement('li');
            li.textContent = 'No .gguf models cached in boot_dir yet.';
            cachedList.append(li);
        } else {
            for (const m of items) {
                const li = document.createElement('li');
                const left = document.createElement('span');
                left.textContent = `${m.file_name} (${m.arch || m.architecture || '?'})`;
                const right = document.createElement('span');
                right.textContent = m.symlink_refused
                    ? 'symlink-refused'
                    : `${m.size_mb} MiB · ${m.verified ? 'sha256-verified' : (m.size_and_header_ok ? 'header+size ok' : 'unverified')}`;
                li.append(left, right);
                cachedList.append(li);
            }
        }
    }

    const offBadge = $('offline-status-badge');
    const offText = $('offline-banner-text');
    if (offBadge && offText) {
        const st = off.state || 'online_primary';
        offBadge.textContent = st;
        offBadge.className = `status-badge ${st === 'online_primary' ? 'ok' : 'warn'}`;
        offText.textContent = off.capability_banner || 'Primary endpoint active.';
    }
}

async function runFitCheck() {
    const custom = $('fit-model-custom')?.value.trim();
    const model = custom || $('fit-model-select')?.value || 'boot-assistant';
    const ctx = Number($('fit-ctx-slider')?.value || 32768);
    const kv = $('fit-kv-select')?.value || 'q8_0';
    const useSim = Boolean($('fit-sim-toggle')?.checked);

    const payload = {
        model_id_or_path: model,
        context_length: ctx,
        kv_precision: kv,
    };
    if (useSim) {
        payload.simulate_hardware_json = {
            os: 'linux',
            arch: 'x86_64',
            cpu_brand: 'Simulated Host (8 GiB)',
            cpu_cores: 8,
            cpu_isa: 'X86Avx2',
            ram_total_mb: 8192,
            ram_available_mb: 8192,
            ram_available_measured: true,
            disk_available_mb: 10240,
        };
    }

    const res = await apiRequest('/api/engine/fit', { method: 'POST', body: payload });
    const simBadge = $('fit-sim-badge');
    if (simBadge) {
        simBadge.textContent = res.simulated ? 'Simulated (simulated: true)' : 'Measured';
        simBadge.className = `status-badge ${res.simulated ? 'warn' : 'ok'}`;
    }
    const box = $('fit-result');
    if (box) {
        box.textContent = [
            `Verdict      : ${res.fits ? 'FITS' : 'DOES NOT FIT'} (simulated=${res.simulated})`,
            `Breakdown    : weight=${res.weight_mb} MiB + recurrent=${res.recurrent_mb} MiB + kv=${res.kv_mb} MiB + scratch=${res.scratch_mb} MiB = ${res.total_required_mb} MiB`,
            `Memory       : usable=${res.usable_memory_mb ?? 'unmeasured'} MiB · headroom=${res.headroom_mb ?? 'unmeasured'} MiB · max_safe_ctx=${res.max_safe_context ?? 'none'}`,
            `Disk         : free=${res.disk_free_mb} MiB · after_4096_reserve=${res.disk_after_reserve_mb ?? 'unmeasured'} MiB`,
            `Notes        : ${(res.measurement_notes || []).join('; ')}`,
        ].join('\n');
    }
}

async function refreshStateMachine() {
    const sim = Boolean($('sm-sim-toggle')?.checked);
    let url = '/api/engine/state-machine';
    if (sim) {
        const simJson = JSON.stringify({
            os: 'linux',
            arch: 'x86_64',
            cpu_brand: 'Simulated Constrained Host',
            cpu_cores: 4,
            cpu_isa: 'X86Avx2',
            ram_total_mb: 4096,
            ram_available_mb: 1500,
            ram_available_measured: true,
            disk_available_mb: 3500,
        });
        url += `?simulate_hardware_json=${encodeURIComponent(simJson)}`;
    }
    const data = await apiRequest(url);
    state.stateMachine = data;
    if (!state.selectedStateId && data.active_state_id) {
        state.selectedStateId = data.active_state_id;
    }
    const badge = $('sm-counts-badge');
    if (badge) {
        badge.textContent = `${data.total_states} states · ${data.total_transitions} transitions · simulated=${data.simulated}`;
        badge.className = `status-badge ${data.simulated ? 'warn' : 'ok'}`;
    }
    renderStateMachineList();
    renderStateMachineDetail();
}

function renderStateMachineList() {
    const list = $('sm-state-list');
    if (!list || !state.stateMachine) return;
    const filter = ($('sm-filter-input')?.value || '').trim().toLowerCase();
    list.replaceChildren();
    for (const s of state.stateMachine.states || []) {
        const hay = `${s.id} ${s.label} ${s.plane} ${s.garden_status}`.toLowerCase();
        if (filter && !hay.includes(filter)) continue;
        const btn = document.createElement('button');
        btn.type = 'button';
        btn.className = `sm-state-btn${s.id === state.selectedStateId ? ' active' : ''}`;
        const left = document.createElement('span');
        left.textContent = s.id;
        const right = document.createElement('span');
        right.className = `status-badge ${s.garden_status === 'FROST' ? 'danger' : s.garden_status === 'WILT' ? 'warn' : 'ok'}`;
        right.textContent = s.garden_status;
        btn.append(left, right);
        btn.addEventListener('click', () => {
            state.selectedStateId = s.id;
            renderStateMachineList();
            renderStateMachineDetail();
        });
        list.append(btn);
    }
}

function renderStateMachineDetail() {
    const pane = $('sm-detail-pane');
    if (!pane || !state.stateMachine) return;
    const st = (state.stateMachine.states || []).find((s) => s.id === state.selectedStateId)
        || (state.stateMachine.states || [])[0];
    if (!st) return;
    const sol = (state.stateMachine.solutions || []).find((x) => x.state_id === st.id);
    const rec = state.stateMachine.recommendations?.[st.id];
    const outbound = (state.stateMachine.transitions || []).filter((t) => t.from === st.id);

    pane.replaceChildren();
    const title = document.createElement('h3');
    title.textContent = `${st.id} — ${st.label} (${st.plane} / ${st.phase} / ${st.garden_status})`;
    const desc = document.createElement('p');
    desc.className = 'muted-text';
    desc.textContent = st.description;

    const recBox = document.createElement('div');
    recBox.className = 'result-box';
    recBox.textContent = rec
        ? [
            `Resource Recommendation (simulated=${rec.simulated}, source=${rec.measurement_source})`,
            `  Compute : tier=${rec.compute_tier} · model=${rec.recommended_model_id} · ctx=${rec.context_length} · max_parallel=${rec.max_parallel_agents}`,
            `  Memory  : ${rec.memory_action}`,
            `  Disk    : ${rec.disk_action}`,
            `  Network : ${rec.network_mode} — ${rec.network_action}`,
        ].join('\n')
        : 'No recommendation';

    const solBox = document.createElement('div');
    solBox.className = 'result-box';
    solBox.textContent = sol
        ? [
            `Find Model       : ${sol.find_good_model_strategy}`,
            `Test Model       : ${sol.test_model_strategy}`,
            `Keep User Active : ${sol.keep_user_active_strategy}`,
            `Self-Heal Offline: ${sol.self_heal_offline_strategy}`,
            `Phi Time/Policy  : ${sol.phi_time_policy_hook}`,
            `Outbound         : ${outbound.map((t) => `${t.id}->${t.to} (${t.trigger})`).join(', ') || 'terminal'}`,
        ].join('\n')
        : '';

    pane.append(title, desc, recBox, solBox);
}

async function refreshAgents() {
    const data = await apiRequest('/api/phi/agents');
    state.agentsData = data;
    const badge = $('fleet-summary-badge');
    const fleetHealth = data.health || data.signal_state || 'observed_signals';
    const warningRows = Number(data.warning_rows) || 0;
    const degradedRows = Number(data.degraded_rows) || 0;
    if (badge) {
        const fleetTone = (fleetHealth === 'degraded' || degradedRows > 0)
            ? 'danger'
            : (fleetHealth === 'warning' || warningRows > 0)
                ? 'warn'
                : (Number(data.total) > 0 ? 'ok' : 'neutral');
        badge.className = `status-badge ${fleetTone}`;
        const summaryParts = [`${data.active} active`, `${data.caveated} caveated`];
        if (warningRows > 0) summaryParts.push(`${warningRows} warning`);
        if (degradedRows > 0) summaryParts.push(`${degradedRows} degraded`);
        if (fleetHealth === 'warning' || fleetHealth === 'degraded') {
            summaryParts.push(fleetHealth);
        }
        badge.textContent = `${data.total} runs (${summaryParts.join(' · ')})`;
    }
    const list = $('agent-fleet-list');
    if (!list) return;
    list.replaceChildren();
    const agents = data.agents || [];
    if (!agents.length) {
        const p = document.createElement('p');
        p.className = 'muted-text';
        p.textContent = 'No supervised subagents running or settled yet.';
        list.append(p);
        return;
    }
    for (const ag of agents) {
        const card = document.createElement('div');
        card.className = 'agent-card';
        const head = document.createElement('div');
        head.className = 'subpanel-head';
        const title = document.createElement('strong');
        title.textContent = `${ag.id} · ${ag.role} (${ag.tier || 'auto'})`;
        const stBadge = document.createElement('span');
        const baseTone = ag.status === 'completed'
            ? 'ok'
            : ag.status === 'completed_with_caveat'
                ? 'warn'
                : (ag.status === 'failed' || ag.status === 'aborted')
                    ? 'danger'
                    : 'neutral';
        const memberTone = ag.signal_state === 'degraded'
            ? 'danger'
            : ag.signal_state === 'warning'
                ? (baseTone === 'danger' ? 'danger' : 'warn')
                : baseTone;
        stBadge.className = `status-badge ${memberTone}`;
        stBadge.textContent = (ag.signal_state === 'warning' || ag.signal_state === 'degraded')
            ? `${ag.status} · ${ag.signal_state}`
            : ag.status;
        head.append(title, stBadge);

        const meta = document.createElement('div');
        meta.className = 'muted-text';
        meta.textContent = `Goal: ${ag.task} | Tokens: ${ag.token_count} | Tainted: ${Boolean(ag.taint_state?.tainted)}`;

        card.append(head, meta);
        if (ag.caveat) {
            const cav = document.createElement('div');
            cav.className = 'status-badge warn';
            cav.textContent = `Caveat: ${ag.caveat}`;
            card.append(cav);
        }

        const btnRow = document.createElement('div');
        btnRow.className = 'btn-row';
        for (const act of ['pause', 'resume', 'abort']) {
            const b = document.createElement('button');
            b.type = 'button';
            b.className = `btn compact${act === 'abort' ? ' danger' : ''}`;
            b.textContent = act;
            b.addEventListener('click', async () => {
                try {
                    await apiRequest(`/api/phi/agents/${encodeURIComponent(ag.id)}/control`, {
                        method: 'POST',
                        body: { action: act },
                    });
                    showToast(`${ag.id}: ${act}`);
                    await refreshAgents();
                } catch (e) {
                    showToast(`Control failed: ${e.message}`);
                }
            });
            btnRow.append(b);
        }

        const steerBtn = document.createElement('button');
        steerBtn.type = 'button';
        steerBtn.className = 'btn compact';
        steerBtn.textContent = 'Steer';
        steerBtn.addEventListener('click', async () => {
            const msg = window.prompt(`Steer ${ag.id}:`, 'Verify tests before finishing.');
            if (!msg) return;
            try {
                await apiRequest(`/api/phi/agents/${encodeURIComponent(ag.id)}/steer`, {
                    method: 'POST',
                    body: { instruction: msg },
                });
                showToast(`Steered ${ag.id}`);
                await refreshAgents();
            } catch (e) {
                showToast(`Steer failed: ${e.message}`);
            }
        });
        btnRow.append(steerBtn);

        const tierSel = document.createElement('select');
        tierSel.className = 'btn compact';
        tierSel.setAttribute('aria-label', `Re-route tier for ${ag.id}`);
        for (const t of ['reflex', 'fast', 'deep']) {
            const opt = document.createElement('option');
            opt.value = t;
            opt.textContent = t;
            if ((ag.tier || 'fast') === t) opt.selected = true;
            tierSel.append(opt);
        }
        const rerouteBtn = document.createElement('button');
        rerouteBtn.type = 'button';
        rerouteBtn.className = 'btn compact';
        rerouteBtn.textContent = 'Re-route Tier';
        rerouteBtn.addEventListener('click', async () => {
            try {
                await apiRequest(`/api/phi/agents/${encodeURIComponent(ag.id)}/control`, {
                    method: 'POST',
                    body: { action: 'reroute_tier', tier: tierSel.value },
                });
                showToast(`${ag.id}: tier -> ${tierSel.value}`);
                await refreshAgents();
            } catch (e) {
                showToast(`Re-route failed: ${e.message}`);
            }
        });
        btnRow.append(tierSel, rerouteBtn);

        if (ag.status === 'completed_with_caveat' || ag.caveat) {
            const verBtn = document.createElement('button');
            verBtn.type = 'button';
            verBtn.className = 'btn compact warn';
            verBtn.textContent = 'Spawn Verifier';
            verBtn.addEventListener('click', async () => {
                try {
                    const out = await apiRequest(`/api/phi/agents/${encodeURIComponent(ag.id)}/control`, {
                        method: 'POST',
                        body: { action: 'verify_caveat' },
                    });
                    showToast(`Spawned Verifier ${out.verifier_run_id}`);
                    await refreshAgents();
                } catch (e) {
                    showToast(`Verify failed: ${e.message}`);
                }
            });
            btnRow.append(verBtn);
        }

        card.append(btnRow);
        list.append(card);
    }
}

async function refreshApprovals() {
    const data = await apiRequest('/api/phi/approvals');
    state.approvalsData = data;
    const badge = $('approvals-badge');
    if (badge) badge.textContent = String(data.count || 0);
    const list = $('approvals-list');
    if (!list) return;
    list.replaceChildren();
    const items = data.pending || [];
    if (!items.length) {
        const p = document.createElement('p');
        p.className = 'muted-text';
        p.textContent = 'No pending directory or JIT edit approvals.';
        list.append(p);
        return;
    }
    for (const req of items) {
        const card = document.createElement('div');
        card.className = 'approval-card';
        const title = document.createElement('strong');
        title.textContent = `${req.tool_name} -> ${req.target_path}`;
        const reason = document.createElement('p');
        reason.className = 'muted-text';
        reason.textContent = `CWD: ${req.current_workdir} | ${req.reason}`;
        const actions = document.createElement('div');
        actions.className = 'btn-row';
        for (const [label, act] of [
            ['Allow Once', 'allow_once'],
            ['Switch CWD', 'switch_cwd_session'],
            ['Persist Path', 'persist_allowed_path'],
            ['Deny', 'deny'],
        ]) {
            const b = document.createElement('button');
            b.type = 'button';
            b.className = `btn compact ${act === 'deny' ? 'danger' : 'primary'}`;
            b.textContent = label;
            b.addEventListener('click', async () => {
                try {
                    await apiRequest(`/api/phi/approvals/${encodeURIComponent(req.id)}`, {
                        method: 'POST',
                        body: { action: act, persist_allowed_path: act === 'persist_allowed_path' },
                    });
                    showToast(`Approval ${req.id}: ${label}`);
                    await refreshApprovals();
                } catch (e) {
                    showToast(`Approval error: ${e.message}`);
                }
            });
            actions.append(b);
        }
        card.append(title, reason, actions);
        list.append(card);
    }
}

async function refreshProjects() {
    const data = await apiRequest('/api/phi/projects');
    state.projectsData = data;
    renderProjects(data);
}

function renderProjects(data) {
    const bd = data.overall_breakdown || {};
    const etaBadge = $('project-eta-badge');
    if (etaBadge) {
        etaBadge.textContent = `ETA: ${bd.eta_display || 'unmeasured'}`;
    }
    const bar = $('honest-progress-bar');
    if (bar) {
        const segs = bar.querySelectorAll('.seg');
        if (segs.length === 4) {
            segs[0].style.width = `${bd.verified_pct || 0}%`;
            segs[1].style.width = `${bd.caveated_pct || 0}%`;
            segs[2].style.width = `${bd.in_flight_pct || 0}%`;
            segs[3].style.width = `${bd.blocked_pct || 0}%`;
        }
    }
    const metrics = $('project-breakdown-metrics');
    if (metrics) {
        metrics.replaceChildren();
        addMetric(metrics, 'Verified %', `${(bd.verified_pct || 0).toFixed(1)}% (${bd.verified_count || 0})`);
        addMetric(metrics, 'Caveated %', `${(bd.caveated_pct || 0).toFixed(1)}% (${bd.caveated_count || 0})`);
        addMetric(metrics, 'In Flight %', `${(bd.in_flight_pct || 0).toFixed(1)}% (${bd.in_flight_count || 0})`);
        addMetric(metrics, 'Blocked %', `${(bd.blocked_pct || 0).toFixed(1)}% (${bd.blocked_count || 0})`);
        addMetric(metrics, 'Active Compute', `${bd.active_compute_secs || 0}s`);
        addMetric(metrics, 'Human Wait', `${bd.human_wait_secs || 0}s`);
        addMetric(metrics, 'Self-Heal', `${bd.self_heal_secs || 0}s`);
        addMetric(metrics, 'Non-P0 Frozen', data.non_p0_spawns_frozen ? 'YES (80% gate)' : 'no');
    }

    const tree = $('projects-tree-container');
    if (!tree) return;
    tree.replaceChildren();
    const projects = data.projects || [];
    if (!projects.length) {
        const p = document.createElement('p');
        p.className = 'muted-text';
        p.textContent = 'No tracked projects yet. Add a project above.';
        tree.append(p);
        return;
    }

    for (const proj of projects) {
        const pCard = document.createElement('div');
        pCard.className = 'project-card';
        const pHead = document.createElement('strong');
        pHead.textContent = `${proj.name} (id: ${proj.id})`;
        pCard.append(pHead);
        for (const ms of proj.milestones || []) {
            const msTitle = document.createElement('div');
            msTitle.className = 'muted-text';
            msTitle.textContent = `Milestone: ${ms.title} (id: ${ms.id})`;
            pCard.append(msTitle);
            for (const task of ms.tasks || []) {
                const row = document.createElement('div');
                row.className = 'task-row';
                const top = document.createElement('div');
                top.className = 'subpanel-head';
                const label = document.createElement('span');
                label.textContent = `[${task.priority}] ${task.title} (id: ${task.id})`;
                const st = document.createElement('span');
                st.className = `status-badge ${task.state === 'verified' ? 'ok' : task.state === 'caveated' ? 'warn' : task.state === 'blocked' ? 'danger' : 'neutral'}`;
                st.textContent = task.state;
                top.append(label, st);

                const ledger = document.createElement('div');
                ledger.className = 'muted-text';
                const tl = task.time_ledger || {};
                ledger.textContent = `compute=${tl.active_compute_secs || 0}s · wait=${tl.human_wait_secs || 0}s · heal=${tl.self_heal_secs || 0}s · timebox=${tl.timebox_secs ?? '-'}s`;

                const actions = document.createElement('div');
                actions.className = 'btn-row';
                const verifyBtn = document.createElement('button');
                verifyBtn.type = 'button';
                verifyBtn.className = 'btn compact primary';
                verifyBtn.textContent = 'Pass DoD & Verify';
                verifyBtn.addEventListener('click', async () => {
                    try {
                        const res = await apiRequest(`/api/phi/projects/tasks/${encodeURIComponent(task.id)}`, {
                            method: 'POST',
                            body: { clean_success: true, test_pass: true, state: 'verified' },
                        });
                        renderProjects(res);
                        showToast(`Task ${task.id}: ${res.task?.state}`);
                    } catch (e) {
                        showToast(`Task update failed: ${e.message}`);
                    }
                });

                const plusComputeBtn = document.createElement('button');
                plusComputeBtn.type = 'button';
                plusComputeBtn.className = 'btn compact';
                plusComputeBtn.textContent = '+60s Compute';
                plusComputeBtn.addEventListener('click', async () => {
                    try {
                        const res = await apiRequest(`/api/phi/projects/tasks/${encodeURIComponent(task.id)}`, {
                            method: 'POST',
                            body: { active_compute_secs_delta: 60, evaluate_tick: true },
                        });
                        renderProjects(res);
                    } catch (e) {
                        showToast(`Compute update failed: ${e.message}`);
                    }
                });

                actions.append(verifyBtn, plusComputeBtn);
                row.append(top, ledger, actions);
                pCard.append(row);
            }
        }
        tree.append(pCard);
    }
}

async function refreshPolicy() {
    const data = await apiRequest('/api/phi/policy');
    const pp = data.project_policy || {};
    $('pol-timebox').value = pp.default_task_timebox_mins ?? 30;
    $('pol-stall').value = pp.stall_replan_mins ?? 10;
    $('pol-cp50').value = pp.checkpoint_pcts?.[0] ?? 50;
    $('pol-cp80').value = pp.checkpoint_pcts?.[1] ?? 80;
    $('pol-focus').value = pp.focus_mode ?? 'balanced';
    $('pol-max-parallel').value = pp.max_parallel_agents ?? 4;
    $('pol-battery-max').value = pp.battery_max_parallel_agents ?? 2;
    $('pol-p0-tier').value = pp.p0_tier ?? 'deep';
    $('pol-normal-tier').value = pp.normal_tier ?? 'fast';
    $('pol-triage-tier').value = pp.triage_tier ?? 'reflex';
    $('pol-dod-clean').checked = pp.require_clean_success !== false;
    $('pol-dod-tests').checked = pp.require_test_pass !== false;
    $('pol-auto-verify').checked = pp.auto_verify_caveats !== false;
    $('pol-block-taint').checked = pp.block_on_taint !== false;
    $('pol-offline-fg').checked = pp.offline_fallback_fg270m !== false;
    const badge = $('policy-mode-badge');
    if (badge) badge.textContent = pp.focus_mode || 'balanced';
}

function clearTourHighlights() {
    document.querySelectorAll('.tour-spotlight-ring').forEach((el) => {
        el.classList.remove('tour-spotlight-ring');
    });
}

function renderTourStep() {
    const overlay = $('tour-overlay');
    if (!overlay) return;
    if (!state.tourOpen) {
        overlay.classList.add('hidden');
        clearTourHighlights();
        return;
    }
    overlay.classList.remove('hidden');
    const step = TOUR_STEPS[state.tourStep];
    switchTab(step.tab);
    clearTourHighlights();
    const target = $(step.targetId);
    if (target) {
        target.classList.add('tour-spotlight-ring');
        target.scrollIntoView({ behavior: 'smooth', block: 'nearest' });
    }
    $('tour-step-counter').textContent = `Step ${state.tourStep + 1} / ${TOUR_STEPS.length}`;
    $('tour-step-title').textContent = step.title;
    $('tour-step-body').textContent = step.body;
    $('tour-step-tip').textContent = step.tip;
    $('tour-back-btn').disabled = state.tourStep === 0;
    $('tour-next-btn').textContent = state.tourStep === TOUR_STEPS.length - 1 ? 'Done' : 'Next';
}

function startTour(idx = 0) {
    state.tourStep = Math.max(0, Math.min(TOUR_STEPS.length - 1, idx));
    state.tourOpen = true;
    renderTourStep();
}

function bindEvents() {
    document.querySelectorAll('.panel-tab').forEach((btn) => {
        btn.addEventListener('click', () => switchTab(btn.dataset.tab));
    });

    $('refresh-all-btn')?.addEventListener('click', () => void refreshAll());
    $('fit-ctx-slider')?.addEventListener('input', (e) => {
        $('fit-ctx-label').textContent = e.target.value;
    });

    $('fit-form')?.addEventListener('submit', async (e) => {
        e.preventDefault();
        try { await runFitCheck(); } catch (err) { $('fit-result').textContent = `Error: ${err.message}`; }
    });

    $('switch-form')?.addEventListener('submit', async (e) => {
        e.preventDefault();
        const target = $('switch-target-input').value.trim();
        const air_gap = $('switch-airgap-check').checked;
        const box = $('engine-action-result');
        try {
            const res = await apiRequest('/api/engine/switch', {
                method: 'POST',
                body: { target, air_gap },
            });
            box.classList.remove('hidden');
            box.textContent = JSON.stringify(res, null, 2);
            await refreshEngineStatus();
        } catch (err) {
            box.classList.remove('hidden');
            box.textContent = `Switch failed: ${err.message}`;
        }
    });

    $('offline-enable-btn')?.addEventListener('click', async () => {
        const box = $('engine-action-result');
        try {
            const res = await apiRequest('/api/engine/offline-fallback', {
                method: 'POST',
                body: { enable: true, air_gap: true },
            });
            box.classList.remove('hidden');
            box.textContent = JSON.stringify(res, null, 2);
            await refreshEngineStatus();
        } catch (err) {
            box.classList.remove('hidden');
            box.textContent = `Offline fallback unavailable: ${err.message}`;
        }
    });

    $('offline-restore-btn')?.addEventListener('click', async () => {
        const box = $('engine-action-result');
        try {
            const res = await apiRequest('/api/engine/offline-fallback', {
                method: 'POST',
                body: { enable: false, air_gap: false },
            });
            box.classList.remove('hidden');
            box.textContent = JSON.stringify(res, null, 2);
            await refreshEngineStatus();
        } catch (err) {
            box.classList.remove('hidden');
            box.textContent = `Restore primary failed: ${err.message}`;
        }
    });

    $('import-form')?.addEventListener('submit', async (e) => {
        e.preventDefault();
        const local_path = $('import-path-input').value.trim();
        const box = $('engine-action-result');
        try {
            const res = await apiRequest('/api/engine/import', {
                method: 'POST',
                body: { local_path },
            });
            box.classList.remove('hidden');
            box.textContent = JSON.stringify(res, null, 2);
            await refreshEngineStatus();
        } catch (err) {
            box.classList.remove('hidden');
            box.textContent = `Import failed: ${err.message}`;
        }
    });

    $('audit-form')?.addEventListener('submit', async (e) => {
        e.preventDefault();
        const model_id_or_path = $('audit-model-input').value.trim() || undefined;
        const honeypot = $('audit-honeypot-check').checked;
        const box = $('audit-result');
        box.textContent = 'Running safety & honeypot audit…';
        try {
            const res = await apiRequest('/api/engine/audit', {
                method: 'POST',
                body: { model_id_or_path, honeypot },
            });
            box.textContent = JSON.stringify(res, null, 2);
        } catch (err) {
            box.textContent = `Audit result: ${err.message}`;
        }
    });

    $('sm-filter-input')?.addEventListener('input', renderStateMachineList);
    $('sm-sim-toggle')?.addEventListener('change', () => void refreshStateMachine());

    $('spawn-agent-form')?.addEventListener('submit', async (e) => {
        e.preventDefault();
        const box = $('spawn-result');
        try {
            const res = await apiRequest('/api/phi/agents/spawn', {
                method: 'POST',
                body: {
                    role: $('spawn-role').value,
                    priority: $('spawn-priority').value,
                    tier: $('spawn-tier').value || undefined,
                    task_id: $('spawn-task-id').value.trim() || undefined,
                    goal: $('spawn-goal').value.trim(),
                },
            });
            box.classList.remove('hidden');
            box.textContent = JSON.stringify(res, null, 2);
            await refreshAgents();
        } catch (err) {
            box.classList.remove('hidden');
            box.textContent = `Spawn failed: ${err.message}`;
        }
    });

    $('refresh-approvals-btn')?.addEventListener('click', () => void refreshApprovals());

    $('project-tick-btn')?.addEventListener('click', async () => {
        const box = $('tick-result-box');
        try {
            const res = await apiRequest('/api/phi/projects', {
                method: 'POST',
                body: { kind: 'tick' },
            });
            renderProjects(res);
            box.classList.remove('hidden');
            box.textContent = JSON.stringify(res.tick_evaluation || {}, null, 2);
        } catch (err) {
            box.classList.remove('hidden');
            box.textContent = `Tick failed: ${err.message}`;
        }
    });

    $('create-project-form')?.addEventListener('submit', async (e) => {
        e.preventDefault();
        try {
            const res = await apiRequest('/api/phi/projects', {
                method: 'POST',
                body: {
                    kind: 'project',
                    name: $('proj-name-input').value.trim(),
                    id: $('proj-id-input').value.trim() || undefined,
                },
            });
            renderProjects(res);
            $('proj-name-input').value = '';
            showToast('Project created');
        } catch (err) {
            showToast(`Create project failed: ${err.message}`);
        }
    });

    $('create-milestone-form')?.addEventListener('submit', async (e) => {
        e.preventDefault();
        try {
            const res = await apiRequest('/api/phi/projects', {
                method: 'POST',
                body: {
                    kind: 'milestone',
                    project_id: $('ms-proj-id-input').value.trim(),
                    title: $('ms-title-input').value.trim(),
                },
            });
            renderProjects(res);
            $('ms-title-input').value = '';
            showToast('Milestone added');
        } catch (err) {
            showToast(`Add milestone failed: ${err.message}`);
        }
    });

    $('create-task-form')?.addEventListener('submit', async (e) => {
        e.preventDefault();
        try {
            const res = await apiRequest('/api/phi/projects', {
                method: 'POST',
                body: {
                    kind: 'task',
                    project_id: $('task-proj-id-input').value.trim(),
                    milestone_id: $('task-ms-id-input').value.trim(),
                    title: $('task-title-input').value.trim(),
                    priority: $('task-priority-select').value,
                },
            });
            renderProjects(res);
            $('task-title-input').value = '';
            showToast('Task added');
        } catch (err) {
            showToast(`Add task failed: ${err.message}`);
        }
    });

    $('phi-policy-form')?.addEventListener('submit', async (e) => {
        e.preventDefault();
        const box = $('policy-save-result');
        try {
            const res = await apiRequest('/api/phi/policy', {
                method: 'POST',
                body: {
                    project_policy: {
                        default_task_timebox_mins: Number($('pol-timebox').value),
                        stall_replan_mins: Number($('pol-stall').value),
                        checkpoint_pcts: [Number($('pol-cp50').value), Number($('pol-cp80').value)],
                        focus_mode: $('pol-focus').value,
                        max_parallel_agents: Number($('pol-max-parallel').value),
                        battery_max_parallel_agents: Number($('pol-battery-max').value),
                        p0_tier: $('pol-p0-tier').value,
                        normal_tier: $('pol-normal-tier').value,
                        triage_tier: $('pol-triage-tier').value,
                        require_clean_success: $('pol-dod-clean').checked,
                        require_test_pass: $('pol-dod-tests').checked,
                        auto_verify_caveats: $('pol-auto-verify').checked,
                        block_on_taint: $('pol-block-taint').checked,
                        offline_fallback_fg270m: $('pol-offline-fg').checked,
                    },
                    persist: $('pol-persist').checked,
                },
            });
            box.classList.remove('hidden');
            box.textContent = JSON.stringify(res.project_policy || res, null, 2);
            $('policy-mode-badge').textContent = res.project_policy?.focus_mode || 'updated';
            showToast(res.persisted ? 'Policy applied & persisted' : 'Policy applied in session');
        } catch (err) {
            box.classList.remove('hidden');
            box.textContent = `Policy error: ${err.message}`;
        }
    });

    // Tour controls
    $('tour-launch-btn')?.addEventListener('click', () => startTour(0));
    $('tour-banner-start')?.addEventListener('click', () => {
        $('tour-banner')?.classList.add('hidden');
        startTour(0);
    });
    $('tour-banner-dismiss')?.addEventListener('click', () => {
        try { localStorage.setItem(TOUR_DISMISSED_KEY, '1'); } catch (_) {}
        $('tour-banner')?.classList.add('hidden');
    });
    $('tour-close-btn')?.addEventListener('click', () => {
        state.tourOpen = false;
        renderTourStep();
    });
    $('tour-back-btn')?.addEventListener('click', () => {
        if (state.tourStep > 0) {
            state.tourStep -= 1;
            renderTourStep();
        }
    });
    $('tour-next-btn')?.addEventListener('click', () => {
        if (state.tourStep < TOUR_STEPS.length - 1) {
            state.tourStep += 1;
            renderTourStep();
        } else {
            state.tourOpen = false;
            renderTourStep();
        }
    });
    $('tour-try-btn')?.addEventListener('click', async () => {
        const step = TOUR_STEPS[state.tourStep];
        if (step?.tryAction) {
            try { await step.tryAction(); } catch (e) { showToast(`Tour action: ${e.message}`); }
        }
    });
}

async function refreshAll() {
    await Promise.all([
        refreshEngineStatus(),
        refreshStateMachine(),
        refreshAgents(),
        refreshApprovals(),
        refreshProjects(),
        refreshPolicy(),
    ]);
}

document.addEventListener('DOMContentLoaded', async () => {
    bindEvents();
    try {
        if (!localStorage.getItem(TOUR_DISMISSED_KEY)) {
            $('tour-banner')?.classList.remove('hidden');
        }
    } catch (_) {
        $('tour-banner')?.classList.remove('hidden');
    }
    try {
        await bootstrapSession();
        await refreshAll();
    } catch (err) {
        showToast(`Bootstrap error: ${err.message}`);
    }
});
