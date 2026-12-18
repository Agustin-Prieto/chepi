<script lang="ts">
	import { fmtCadence, fmtCost, fmtRel, fmtSince, fmtTokens } from '../lib/format';
	import { store } from '../lib/store.svelte';

	let tab = $state<'status' | 'routines' | 'usage'>('status');

	const bot = $derived(store.activeBot);
	const running = $derived(bot ? store.runningFor(bot.id) : []);
	const botUsage = $derived(bot ? store.data.usage_today.per_bot?.[bot.id] : undefined);
	const routines = $derived(bot ? store.routinesFor(bot.id) : []);

	// Load (or refresh) the active bot's routines when the tab opens.
	$effect(() => {
		if (tab === 'routines' && bot) void store.ensureRoutines(bot.id);
	});

	function onTabKey(e: KeyboardEvent): void {
		if (e.key !== 'ArrowRight' && e.key !== 'ArrowLeft') return;
		const current = e.currentTarget as HTMLButtonElement;
		const tabs = Array.from(current.parentElement!.querySelectorAll<HTMLButtonElement>('.tab'));
		const i = tabs.indexOf(current);
		if (i === -1) return;
		e.preventDefault();
		const next = tabs[(i + (e.key === 'ArrowRight' ? 1 : tabs.length - 1)) % tabs.length]!;
		next.focus();
		next.click();
	}
</script>

<aside class="side" aria-label="Bot context">
	<div class="tabs" role="tablist" aria-label="Bot panels">
		<button class="tab" role="tab" aria-selected={tab === 'status'} aria-controls="panel-status" type="button" onkeydown={onTabKey} onclick={() => (tab = 'status')}>Status</button>
		<button class="tab" role="tab" aria-selected={tab === 'routines'} aria-controls="panel-routines" type="button" onkeydown={onTabKey} onclick={() => (tab = 'routines')}>Routines</button>
		<button class="tab" role="tab" aria-selected={tab === 'usage'} aria-controls="panel-usage" type="button" onkeydown={onTabKey} onclick={() => (tab = 'usage')}>Usage</button>
	</div>

	<div class="side-scroll">
		<div class="panel" role="tabpanel" id="panel-status" aria-labelledby="tab-status" hidden={tab !== 'status'}>
			{#if bot}
				<section>
					<h2>Brain</h2>
					<dl class="kv">
						<dt>Provider</dt>
						<dd>{bot.provider ?? '—'}</dd>
						<dt>Model</dt>
						<dd>{bot.model ?? '—'}</dd>
						<dt>Runtime</dt>
						<dd>chepi</dd>
					</dl>
				</section>
				<section>
					<h2>Computer</h2>
					<dl class="kv">
						<dt>Target</dt>
						<dd>{bot.computer ?? '—'}</dd>
						<dt>Workdir</dt>
						<dd>{bot.workdir ?? '—'}</dd>
					</dl>
				</section>
				<section>
					<h2>Running now</h2>
					{#if running.length}
						{#each running as w (w.id)}
							<div class="running">
								<div class="row">
									<span class="dot on"></span>
									<strong>{bot.name}</strong>
									{#if fmtSince(w.started_at)}<span class="el">{fmtSince(w.started_at)}</span>{/if}
								</div>
								<p class="sub">Work · “{w.title ?? w.id}”</p>
								<div class="bar" aria-hidden="true"><span></span></div>
							</div>
						{/each}
					{:else}
						<p class="side-note">Nothing running right now.</p>
					{/if}
				</section>
			{:else}
				<p class="side-note">{store.loaded ? 'Select a bot from the rail.' : 'Connecting…'}</p>
			{/if}
		</div>

		<div class="panel" role="tabpanel" id="panel-routines" aria-labelledby="tab-routines" hidden={tab !== 'routines'}>
			{#if bot}
				<section>
					<h2>{bot.name} routines</h2>
					{#if !store.routinesLoaded[bot.id] && store.routinesLoading}
						<p class="side-note">Loading…</p>
					{:else if routines.length}
						{#each routines as r (r.id)}
							<div class="routine">
								<div class="info">
									<div class="name">{r.label}</div>
									<div class="sched">{fmtCadence(r.every_secs)}</div>
									<div class="last">last run: {fmtRel(r.last_run)}</div>
								</div>
								<button
									class="switch"
									role="switch"
									aria-checked={r.enabled}
									aria-label="{r.label} on/off"
									type="button"
									onclick={() => store.toggleRoutine(bot.id, r)}
								></button>
							</div>
						{/each}
					{:else}
						<p class="side-note">No routines yet.</p>
						<p class="side-hint">
							Add one in
							<button class="linklike" type="button" onclick={() => store.openBotSettings(bot.id)}>bot settings</button>.
						</p>
					{/if}
				</section>
			{:else}
				<p class="side-note">{store.loaded ? 'Select a bot from the rail.' : 'Connecting…'}</p>
			{/if}
		</div>

		<div class="panel" role="tabpanel" id="panel-usage" aria-labelledby="tab-usage" hidden={tab !== 'usage'}>
			{#if bot}
				<section>
					<h2>{bot.name}, today</h2>
					{#if botUsage}
						<dl class="kv">
							<dt>Runs</dt>
							<dd>{botUsage.runs ?? '—'}</dd>
							<dt>Tokens</dt>
							<dd>{fmtTokens(botUsage.tokens_in)} in · {fmtTokens(botUsage.tokens_out)} out</dd>
							<dt>Cost</dt>
							<dd>{fmtCost(botUsage.cost)}</dd>
						</dl>
					{:else}
						<p class="side-note">Per-bot usage arrives with the usage ledger (step 6).</p>
					{/if}
				</section>
			{/if}
			<section>
				<h2>All bots, today</h2>
				<dl class="kv">
					<dt>Runs</dt>
					<dd>{store.data.usage_today.runs ?? '—'}</dd>
					<dt>Tokens</dt>
					<dd>{fmtTokens(store.data.usage_today.tokens_in)} in · {fmtTokens(store.data.usage_today.tokens_out)} out</dd>
					<dt>Cost</dt>
					<dd>{fmtCost(store.data.usage_today.cost)}</dd>
				</dl>
			</section>
		</div>
	</div>
</aside>
