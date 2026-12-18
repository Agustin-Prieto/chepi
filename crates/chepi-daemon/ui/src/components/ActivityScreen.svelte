<script lang="ts">
	import { fmtClock, fmtCost, fmtTokens } from '../lib/format';
	import { store } from '../lib/store.svelte';
	import type { RunRow } from '../lib/types';

	// Contextual right-sidebar tabs (artboard 08): By bot / Periods.
	let tab = $state<'by-bot' | 'periods'>('by-bot');

	const runs: RunRow[] = $derived(store.runs);
	const usage = $derived(store.data.usage_today);

	const todayStart = $derived.by(() => {
		const d = new Date();
		d.setHours(0, 0, 0, 0);
		return d.getTime();
	});

	// Newest first, defensively (the daemon already sorts).
	const sortedRuns = $derived.by(() =>
		[...runs].sort((a, b) => stampOf(b.started_at) - stampOf(a.started_at))
	);

	// The audit log, today's window only (artboard: «Audit log · today»).
	const auditToday = $derived.by(() =>
		[...store.audit]
			.sort((a, b) => stampOf(b.at) - stampOf(a.at))
			.filter((row) => row.at && new Date(row.at).getTime() >= todayStart)
	);

	function stampOf(iso?: string | null): number {
		if (!iso) return 0;
		const t = new Date(iso).getTime();
		return Number.isNaN(t) ? 0 : t;
	}

	function triggerLabel(run: RunRow): string {
		return run.origin ?? 'work';
	}

	function outcomeClass(outcome?: string | null): string {
		if (outcome === 'ok') return 'ok';
		if (outcome === 'failed' || outcome === 'error') return 'fail';
		if (outcome === 'running') return 'paused';
		return '';
	}

	function openRun(run: RunRow): void {
		if (run.work_id) store.openTranscript(run.work_id);
	}

	// Today, by bot: every registered bot, zero rows included (artboard 08).
	const byBot = $derived.by(() => {
		const perBot = usage.per_bot ?? {};
		const rows = store.data.bots.map((bot) => {
			const bucket = perBot[bot.id];
			return {
				id: bot.id,
				name: bot.name,
				runs: bucket?.runs ?? 0,
				cost: bucket?.cost ?? 0,
				zero: !bucket || !bucket.runs
			};
		});
		// Bots unknown to /api/state but present in the ledger still count.
		for (const [id, bucket] of Object.entries(perBot)) {
			if (store.data.bots.some((bot) => bot.id === id)) continue;
			rows.push({ id, name: store.botName(id), runs: bucket.runs ?? 0, cost: bucket.cost ?? 0, zero: false });
		}
		return rows;
	});
</script>

<main class="main main-scroll">
	<div class="page wide">
		<div class="page-id">
			<span>Activity</span>
			<span class="sep" aria-hidden="true">·</span>
			<span>today</span>
			<span class="sep" aria-hidden="true">·</span>
			<span>{usage.runs ?? 0} runs</span>
		</div>

		<div class="card">
			<p class="summary">
				<b>{fmtCost(usage.cost)}</b> total · {fmtTokens(usage.tokens_in)} in ·
				{fmtTokens(usage.tokens_out)} out · {usage.runs ?? 0} runs
			</p>
		</div>

		<section class="sec" aria-labelledby="g-runs">
			<h2 id="g-runs">Recent runs</h2>
			<div class="card zero">
				{#if sortedRuns.length}
					<table class="dtbl">
						<thead>
							<tr>
								<th scope="col">Time</th>
								<th scope="col">Bot</th>
								<th scope="col">Trigger</th>
								<th scope="col" class="col-model">Model</th>
								<th scope="col">In</th>
								<th scope="col">Out</th>
								<th scope="col">Cost</th>
								<th scope="col">Outcome</th>
							</tr>
						</thead>
						<tbody>
							{#each sortedRuns as run (run.id)}
								{@const botName = store.botName(run.bot_id)}
								<tr>
									<td class="time">{fmtClock(run.started_at)}</td>
									<td>
										{#if run.work_id}
											<button
												class="rowlink"
												type="button"
												title="Open the run transcript"
												onclick={() => openRun(run)}>{botName}</button
											>
										{:else}
											<span class="tname">{botName}</span>
										{/if}
									</td>
									<td class="trig">{triggerLabel(run)}</td>
									<td class="model">{run.model ?? '—'}</td>
									<td class="num">{fmtTokens(run.tokens_in)}</td>
									<td class="num">{fmtTokens(run.tokens_out)}</td>
									<td class="num">{fmtCost(run.cost)}</td>
									<td><span class="out {outcomeClass(run.outcome)}">{run.outcome ?? '—'}</span></td>
								</tr>
							{/each}
						</tbody>
					</table>
				{:else}
					<p class="tbl-empty pad">
						{store.activityLoading ? 'Loading runs…' : 'No runs today yet.'}
					</p>
				{/if}
			</div>
		</section>

		<section class="sec" aria-labelledby="g-audit">
			<h2 id="g-audit">Audit log · today</h2>
			<div class="card zero">
				{#if auditToday.length}
					<table class="dtbl">
						<thead>
							<tr>
								<th scope="col">Time</th>
								<th scope="col">Bot</th>
								<th scope="col">Action</th>
								<th scope="col">Computer</th>
								<th scope="col">Outcome</th>
							</tr>
						</thead>
						<tbody>
							{#each auditToday as row (row.id)}
								<tr>
									<td class="time">{fmtClock(row.at)}</td>
									<td><span class="tname">{store.botName(row.bot)}</span></td>
									<td class="model">{row.what ?? '—'}</td>
									<td class="time">{row.computer ?? '—'}</td>
									<td>
										<span class="out {row.outcome === 'ok' ? 'ok' : 'fail'}">{row.outcome ?? '—'}</span>
									</td>
								</tr>
							{/each}
						</tbody>
					</table>
				{:else}
					<p class="tbl-empty pad">
						{store.activityLoading ? 'Loading the audit log…' : 'No audit entries today.'}
					</p>
				{/if}
			</div>
			<p class="faint">Every auto-approved execution is written to the audit log.</p>
		</section>
	</div>
</main>

<aside class="side" aria-label="Activity context">
	<div class="tabs" role="tablist" aria-label="Activity panels">
		<button
			class="tab"
			role="tab"
			aria-selected={tab === 'by-bot'}
			type="button"
			onclick={() => (tab = 'by-bot')}>By bot</button
		>
		<button
			class="tab"
			role="tab"
			aria-selected={tab === 'periods'}
			type="button"
			onclick={() => (tab = 'periods')}>Periods</button
		>
	</div>

	<div class="side-scroll">
		<div class="panel" role="tabpanel" hidden={tab !== 'by-bot'}>
			<section>
				<h2>Today, by bot</h2>
				{#if byBot.length}
					<div>
						{#each byBot as row (row.id)}
							<div class="stat" class:zero={row.zero}>
								<span class="sname">{row.name}</span>
								<span class="sruns">{row.runs} runs</span>
								<span class="scost">{fmtCost(row.cost)}</span>
							</div>
						{/each}
						<div class="stat total">
							<span class="sname">Total</span>
							<span class="sruns">{usage.runs ?? 0} runs</span>
							<span class="scost">{fmtCost(usage.cost)}</span>
						</div>
					</div>
				{:else}
					<p class="side-note">No usage recorded yet today.</p>
				{/if}
			</section>
			<section>
				<p class="side-note">
					Runs cover chat, routines and work. Cost is measured per provider call and rounded at the
					run level.
				</p>
			</section>
		</div>

		<div class="panel" role="tabpanel" hidden={tab !== 'periods'}>
			<section>
				<h2>Period</h2>
				<ul class="periods">
					<li>
						<span class="current">Today <span class="meta">{usage.runs ?? 0} runs · {fmtCost(usage.cost)}</span></span>
					</li>
					<li><span>Yesterday <span class="meta">not wired yet</span></span></li>
					<li><span>7 days <span class="meta">not wired yet</span></span></li>
				</ul>
			</section>
			<section>
				<p class="side-note">Periods are the same run table scoped to the window; today only for now.</p>
			</section>
		</div>
	</div>
</aside>
