<script lang="ts">
	import { fmtCost } from '../lib/format';
	import { store } from '../lib/store.svelte';
	import type { Bot } from '../lib/types';

	let { open = false, inert = false }: { open?: boolean; inert?: boolean } = $props();

	let query = $state('');

	const groups = $derived.by(() => {
		const q = query.trim().toLowerCase();
		return store.data.catervas
			.map((c) => ({
				caterva: c,
				bots: store.data.bots.filter(
					(b) =>
						b.caterva_id === c.id &&
						(!q || b.name.toLowerCase().includes(q) || c.name.toLowerCase().includes(q))
				)
			}))
			.filter((g) => !q || g.bots.length > 0);
	});

	const workHits = $derived.by(() => {
		const q = query.trim().toLowerCase();
		if (!q) return [];
		return store.data.running_works.filter((w) => (w.title ?? w.id).toLowerCase().includes(q));
	});

	const noMatches = $derived(
		query.trim().length > 0 && groups.length === 0 && workHits.length === 0
	);

	function rowState(bot: Bot): { running: boolean; on: boolean; label: string } {
		const running = store.isRunning(bot.id);
		const on = bot.enabled !== false;
		return { running, on, label: running ? 'running' : !on ? 'off' : (bot.status ?? 'idle') };
	}

	function isCreatingHere(catervaId: string): boolean {
		return store.screen === 'create-bot' && store.createCatervaId === catervaId;
	}

	function openConnections(e: Event): void {
		e.preventDefault();
		store.openConnections();
	}

	function openActivity(e: Event): void {
		e.preventDefault();
		store.openActivity();
	}
</script>

<nav class="rail" id="rail" data-open={open ? '' : undefined} inert={inert} aria-label="Bots by caterva">
	<div class="rail-top">
		<label class="search">
			<svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true">
				<circle cx="7" cy="7" r="4.5" />
				<path d="m10.5 10.5 3 3" />
			</svg>
			<span class="visually-hidden">Search bots, catervas, works</span>
			<input id="rail-search" type="search" placeholder="Search bots" autocomplete="off" bind:value={query} />
			<kbd>⌘K</kbd>
		</label>
	</div>

	<div class="rail-scroll">
		{#each groups as g (g.caterva.id)}
			<section class="group">
				<h2 class="group-title">
					{g.caterva.name}
					<button
						class="add"
						class:lit={isCreatingHere(g.caterva.id)}
						type="button"
						aria-label="New bot in {g.caterva.name}"
						title="New bot in {g.caterva.name}"
						onclick={() => store.openCreateBot(g.caterva.id)}>+</button
					>
				</h2>
				<ul>
					{#each g.bots as bot (bot.id)}
						{@const st = rowState(bot)}
						<li>
							<button
								class="bot"
								class:is-active={bot.id === store.activeBotId && store.screen === 'chat'}
								aria-current={bot.id === store.activeBotId && store.screen === 'chat' ? 'page' : undefined}
								type="button"
								onclick={() => store.selectBot(bot.id)}
							>
								<span class="dot" class:on={st.on}></span>
								<span class="name">{bot.name}</span>
								{#if st.running}
									<span class="pulse" title="running now"></span>
								{:else}
									<span class="state">{st.label}</span>
								{/if}
							</button>
						</li>
					{/each}
				</ul>
			</section>
		{/each}

		{#if workHits.length}
			<section class="group">
				<h2 class="group-title">Works</h2>
				<ul>
					{#each workHits as w (w.id)}
						<li>
							<span class="bot">
								<span class="pulse" title="running now"></span>
								<span class="name">{w.title ?? w.id}</span>
							</span>
						</li>
					{/each}
				</ul>
			</section>
		{/if}

		{#if noMatches}
			<p class="rail-empty">No matches for “{query.trim()}”</p>
		{/if}
	</div>

	<div class="rail-foot">
		<div class="usage">
			<b>{fmtCost(store.data.usage_today.cost)}</b> today · {store.data.usage_today.runs ?? 0} runs
		</div>
		<div class="links">
			<a
				href="#connections"
				aria-current={store.screen === 'connections' ? 'page' : undefined}
				onclick={openConnections}>Connections</a
			>
			<a
				href="#activity"
				aria-current={store.screen === 'activity' ? 'page' : undefined}
				onclick={openActivity}>Activity</a
			>
		</div>
		<span class="sse" class:reconnecting={store.sseStatus !== 'open'}>
			<span class="dot" class:on={store.sseStatus === 'open'}></span>
			{store.sseStatus === 'open' ? 'live' : store.sseStatus}
		</span>
	</div>
</nav>
