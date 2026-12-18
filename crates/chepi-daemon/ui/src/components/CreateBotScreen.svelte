<script lang="ts">
	import { store } from '../lib/store.svelte';
	import type { Bot } from '../lib/types';
	import ModelPicker from './ModelPicker.svelte';

	let { initialCatervaId = null }: { initialCatervaId?: string | null } = $props();

	const SWATCHES = [
		{ value: '#a98bf8', label: 'Violet' },
		{ value: '#5ec98a', label: 'Green' },
		{ value: '#e2b45c', label: 'Amber' },
		{ value: '#6fb4f0', label: 'Blue' },
		{ value: '#e08c8c', label: 'Red' }
	];

	const INSTRUCTION_CAP = 8192;

	let name = $state('');
	let catervaId = $state('');
	let color = $state(SWATCHES[0]!.value);
	let instructions = $state('');
	let connectionId = $state('');
	let model = $state('');
	let computer = $state<'local' | 'none' | 'container' | 'devbox'>('local');
	let workdir = $state('');
	let pickerOpen = $state(false);
	let creating = $state(false);
	let error = $state<string | null>(null);

	// Follow a `+` clicked on another caterva while this screen is open,
	// and default to the caterva the `+` was clicked on (or the first one).
	$effect(() => {
		const next = store.createCatervaId ?? initialCatervaId;
		if (next) catervaId = next;
		else if (!catervaId && store.data.catervas.length) catervaId = store.data.catervas[0]!.id;
	});

	$effect(() => {
		void store.ensureConnections();
	});

	const catervas = $derived(store.data.catervas);
	const llmConnections = $derived(store.connections.filter((c) => (c.kind ?? 'llm') === 'llm'));
	const selected = $derived(llmConnections.find((c) => c.id === connectionId));
	const catervaName = $derived(catervas.find((c) => c.id === catervaId)?.name ?? catervaId);
	const instructionBytes = $derived(new TextEncoder().encode(instructions).length);
	const canCreate = $derived(name.trim().length > 0 && catervaId.length > 0 && !creating);

	// Default to the first provider connection once they load.
	$effect(() => {
		if (!connectionId && llmConnections.length) connectionId = llmConnections[0]!.id;
	});

	const catervaOptions = $derived.by(() => {
		const list = [...catervas];
		if (catervaId && !list.some((c) => c.id === catervaId)) list.unshift({ id: catervaId, name: catervaId });
		return list;
	});

	async function submit(e: Event): Promise<void> {
		e.preventDefault();
		if (!canCreate) return;
		creating = true;
		error = null;
		const bot: Bot | null = await store.createBot({
			name: name.trim(),
			caterva_id: catervaId,
			color,
			instructions: instructions.trim() || undefined,
			provider: connectionId || undefined,
			model: model || undefined,
			computer,
			workdir: computer === 'local' && workdir.trim() ? workdir.trim() : undefined
		});
		creating = false;
		if (!bot) {
			error = store.lastError ?? 'Could not create the bot.';
		}
	}

	function cancel(): void {
		store.screen = 'chat';
	}
</script>

<main class="main">
	<form class="page" onsubmit={submit}>
		<div class="page-id">
			<span class="tn">New bot</span>
			<span class="sep" aria-hidden="true">·</span>
			<span>{catervaName || '—'}</span>
		</div>

		<section class="sec" aria-labelledby="c-id">
			<h2 id="c-id">Identity</h2>
			<div class="card">
				<div class="field">
					<label for="bot-name">Name</label>
					<input id="bot-name" type="text" placeholder="e.g. Reviewer" bind:value={name} />
				</div>
				<div class="field">
					<label for="bot-caterva">Caterva</label>
					<select id="bot-caterva" bind:value={catervaId}>
						{#each catervaOptions as c (c.id)}
							<option value={c.id}>{c.name}</option>
						{/each}
					</select>
				</div>
				<div class="field">
					<span id="color-label" class="hint">Color</span>
					<div class="swatches" role="group" aria-labelledby="color-label">
						{#each SWATCHES as sw (sw.value)}
							<button
								class="swatch"
								type="button"
								style="background:{sw.value}"
								aria-label={sw.label}
								aria-pressed={color === sw.value}
								onclick={() => (color = sw.value)}
							></button>
						{/each}
					</div>
				</div>
				<div class="field">
					<label for="bot-instructions">Instructions</label>
					<textarea id="bot-instructions" rows="4" placeholder="What this bot should do, read first, and never do…" bind:value={instructions}></textarea>
					<p class="hint">{instructionBytes} / {INSTRUCTION_CAP} bytes</p>
				</div>
			</div>
		</section>

		<section class="sec" aria-labelledby="c-brain">
			<h2 id="c-brain">Brain</h2>
			<div class="card">
				<div class="field">
					<label for="bot-provider">Provider connection</label>
					{#if llmConnections.length}
						<select id="bot-provider" bind:value={connectionId}>
							{#each llmConnections as c (c.id)}
								<option value={c.id}>{c.name ?? c.id}{c.models?.length ? ` (${c.models.length} models)` : ''}</option>
							{/each}
						</select>
					{:else}
						<p class="side-note">No provider connections yet — add one with the daemon CLI first.</p>
					{/if}
				</div>
				<div class="field">
					<label for="bot-model">Model</label>
					<div class="inline">
						<input class="grow mono" id="bot-model" type="text" value={model || 'Not chosen yet'} readonly />
						<button class="btn" type="button" onclick={() => (pickerOpen = true)}>Choose model…</button>
					</div>
				</div>
				<div class="field">
					<label for="bot-runtime">Runtime</label>
					<select id="bot-runtime" disabled>
						<option selected>chepi — own harness (default)</option>
						<option disabled>delegated — pi/gentle-shell (v3)</option>
						<option disabled>delegated — opencode (v3)</option>
					</select>
				</div>
			</div>
		</section>

		<section class="sec" aria-labelledby="c-computer">
			<h2 id="c-computer">Computer</h2>
			<div class="choices" role="radiogroup" aria-labelledby="c-computer">
				<label class="choice">
					<input type="radio" name="computer" value="local" bind:group={computer} />
					<span>
						<span class="ctitle">Local directory</span>
						<span class="cdesc">Tools run on this machine inside one directory. This is the security boundary.</span>
					</span>
				</label>
				<div class="card" style="gap: 10px">
					<div class="field">
						<label for="bot-workdir">Workdir</label>
						<input class="mono" id="bot-workdir" type="text" placeholder="~/" bind:value={workdir} />
					</div>
				</div>
				<label class="choice">
					<input type="radio" name="computer" value="none" bind:group={computer} />
					<span>
						<span class="ctitle">No computer</span>
						<span class="cdesc">Converses, reads its library and fetches the web through chepi. No files, no shell.</span>
					</span>
				</label>
				<label class="choice later">
					<input type="radio" name="computer" value="container" disabled />
					<span>
						<span class="ctitle">Container <span class="tag">v3</span></span>
						<span class="cdesc">Isolated container on the devbox.</span>
					</span>
				</label>
				<label class="choice later">
					<input type="radio" name="computer" value="devbox" disabled />
					<span>
						<span class="ctitle">Devbox over SSH <span class="tag">v3</span></span>
						<span class="cdesc">Another machine through a computer connection.</span>
					</span>
				</label>
			</div>
		</section>

		{#if error}<p class="form-error">{error}</p>{/if}

		<div class="actions">
			<button class="btn accent" type="submit" disabled={!canCreate}>Create bot</button>
			<button class="btn" type="button" onclick={cancel}>Cancel</button>
			<span class="faint">Tools start from the recommended set; edit them after creating.</span>
		</div>
	</form>
</main>

{#if pickerOpen}
	<ModelPicker
		connections={selected ? [selected] : []}
		current={model}
		onpick={(id) => {
			model = id;
			pickerOpen = false;
		}}
		onclose={() => (pickerOpen = false)}
	/>
{/if}
