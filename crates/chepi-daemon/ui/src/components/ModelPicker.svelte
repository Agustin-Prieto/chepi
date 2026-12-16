<script lang="ts">
	import type { Connection } from '../lib/types';

	let {
		connections,
		current = '',
		onpick,
		onclose
	}: {
		connections: Connection[];
		current?: string;
		onpick: (modelId: string) => void;
		onclose: () => void;
	} = $props();

	let query = $state('');
	let custom = $state('');
	let listEl: HTMLElement | undefined = $state();
	let searchEl: HTMLInputElement | undefined = $state();
	let dialogEl: HTMLElement | undefined = $state();

	type ModelHit = { conn: Connection; id: string; name: string };

	const groups = $derived.by(() => {
		const q = query.trim().toLowerCase();
		return connections
			.map((conn) => {
				const models: ModelHit[] = (conn.models ?? [])
					.map((m) => ({ conn, id: m, name: m }))
					.filter(
						(m) =>
							!q ||
							`${m.id} ${m.name} ${conn.name ?? ''} ${conn.provider ?? ''}`.toLowerCase().includes(q)
					);
				return { conn, models };
			})
			.filter((g) => g.models.length > 0);
	});

	const total = $derived(connections.reduce((n, c) => n + (c.models?.length ?? 0), 0));
	const providerCount = $derived(groups.length);

	function displayId(hit: ModelHit): string {
		if (hit.id.includes('/')) return hit.id;
		const prefix = hit.conn.provider ?? hit.conn.id;
		return `${prefix}/${hit.id}`;
	}

	function pick(id: string): void {
		onpick(id);
	}

	function pickCustom(): void {
		const v = custom.trim();
		if (v) pick(v);
	}

	$effect(() => {
		// Click outside the dialog closes it; Escape too.
		const onDown = (e: MouseEvent): void => {
			if (dialogEl && !dialogEl.contains(e.target as Node)) onclose();
		};
		const onKey = (e: KeyboardEvent): void => {
			if (e.key === 'Escape') {
				e.preventDefault();
				onclose();
			}
		};
		window.addEventListener('mousedown', onDown, true);
		window.addEventListener('keydown', onKey);
		return () => {
			window.removeEventListener('mousedown', onDown, true);
			window.removeEventListener('keydown', onKey);
		};
	});

	$effect(() => {
		searchEl?.focus();
	});

	function onSearchKey(e: KeyboardEvent): void {
		if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
		const hits = Array.from(listEl?.querySelectorAll<HTMLButtonElement>('.hit:not([hidden])') ?? []);
		if (!hits.length) return;
		e.preventDefault();
		const i = hits.indexOf(document.activeElement as HTMLButtonElement);
		const next = e.key === 'ArrowDown' ? Math.min(hits.length - 1, i + 1) : Math.max(0, i - 1);
		hits[next]!.focus();
	}
</script>

<div class="backdrop">
	<div class="picker" role="dialog" aria-modal="true" aria-labelledby="picker-title" bind:this={dialogEl}>
		<h2 id="picker-title" class="visually-hidden">Change model</h2>
		<div class="head">
			<svg width="15" height="15" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true">
				<circle cx="7" cy="7" r="4.5" />
				<path d="m10.5 10.5 3 3" />
			</svg>
			<label for="model-q" class="visually-hidden">Search models by name, id or provider</label>
			<input id="model-q" type="text" placeholder="Search models by name, id or provider" autocomplete="off" bind:this={searchEl} bind:value={query} onkeydown={onSearchKey} />
			<kbd>esc</kbd>
		</div>
		<div class="list" bind:this={listEl}>
			{#each groups as g (g.conn.id)}
				<div data-group>
					<h2>{g.conn.name ?? g.conn.id}{g.conn.provider ? ` — ${g.conn.provider}` : ''}</h2>
					{#each g.models as hit (hit.id)}
						<button class="hit" class:current={hit.id === current} type="button" onclick={() => pick(hit.id)}>
							<span>
								<span class="mname">{hit.name}</span><br />
								<span class="mid">{displayId(hit)}</span>
							</span>
							{#if hit.id === current}
								<span class="right"><span class="check">selected</span></span>
							{/if}
						</button>
					{/each}
				</div>
			{/each}
			<div data-group>
				<h2>Custom id</h2>
				<div class="custom">
					<label for="custom-id" class="visually-hidden">Custom model id</label>
					<input id="custom-id" type="text" placeholder="provider/model-id" bind:value={custom} onkeydown={(e) => { if (e.key === 'Enter') { e.preventDefault(); pickCustom(); } }} />
					<button class="btn" type="button" onclick={pickCustom}>Use custom id</button>
				</div>
			</div>
		</div>
		<div class="foot">
			<span><kbd>↑</kbd> <kbd>↓</kbd> navigate</span>
			<span><kbd>↵</kbd> select</span>
			<span><kbd>esc</kbd> close</span>
			<span style="margin-left: auto">{total} models · {providerCount} providers</span>
		</div>
	</div>
</div>
