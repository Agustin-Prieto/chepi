<script lang="ts">
	import type { PatchBotPayload } from '../lib/api';
	import { fmtCadence, parseCadence } from '../lib/format';
	import { store } from '../lib/store.svelte';
	import type { Bot, ToolPolicy, ToolRow } from '../lib/types';
	import ModelPicker from './ModelPicker.svelte';

	let { bot }: { bot: Bot } = $props();

	const SWATCHES = [
		{ value: '#a98bf8', label: 'Violet' },
		{ value: '#5ec98a', label: 'Green' },
		{ value: '#e2b45c', label: 'Amber' },
		{ value: '#6fb4f0', label: 'Blue' },
		{ value: '#e08c8c', label: 'Red' }
	];

	// Gentle's instruction limit, enforced client-side before save.
	const INSTRUCTION_CAP = 8192;

	// Client-side tool catalog (design §6). Bots created before this screen
	// may carry no tool list on the wire, so the table seeds empty and rows
	// are added explicitly.
	const TOOL_CATALOG: { tool: string; desc: string }[] = [
		{ tool: 'exec', desc: 'Run a command on the computer' },
		{ tool: 'fs', desc: 'read, write, edit, glob, grep files' },
		{ tool: 'http', desc: 'HTTP requests' },
		{ tool: 'web_fetch', desc: 'Fetch a page through chepi, not the computer' },
		{ tool: 'library', desc: "Read and write the bot's own notes" },
		{ tool: 'ask_user', desc: 'Ask a question; suspends the loop until you answer' },
		{ tool: 'send_to_bot', desc: "Message another bot in this bot's caterva" }
	];
	const POLICIES: ToolPolicy[] = ['auto', 'ask', 'deny'];

	let name = $state('');
	let color = $state(SWATCHES[0]!.value);
	let instructions = $state('');
	let connectionId = $state('');
	let model = $state('');
	let computer = $state<'local' | 'none'>('none');
	let workdir = $state('');
	let tools = $state<ToolRow[]>([]);
	let newTool = $state('');
	let routineLabel = $state('');
	let routineCadence = $state('');
	let pickerOpen = $state(false);
	let saving = $state(false);
	let savedFlash = $state(false);
	let formError = $state<string | null>(null);

	// Seed the form once per bot (re-seeded after a successful save below).
	let seededBotId = $state<string | null>(null);

	function seed(b: Bot): void {
		name = b.name;
		color = b.color ?? SWATCHES[0]!.value;
		instructions = b.instructions ?? '';
		connectionId = b.provider ?? '';
		model = b.model ?? '';
		computer = b.computer === 'local' ? 'local' : 'none';
		workdir = b.workdir ?? '';
		tools = (b.tools ?? []).map((t) => ({ tool: t.tool, policy: t.policy }));
		newTool = '';
		savedFlash = false;
		formError = null;
	}

	$effect(() => {
		if (seededBotId === bot.id) return;
		seededBotId = bot.id;
		seed(bot);
	});

	$effect(() => {
		void store.ensureConnections();
		void store.ensureRoutines(bot.id);
	});

	const catervaName = $derived(store.data.catervas.find((c) => c.id === bot.caterva_id)?.name ?? bot.caterva_id);
	const llmConnections = $derived(store.connections.filter((c) => (c.kind ?? 'llm') === 'llm'));
	const selected = $derived(llmConnections.find((c) => c.id === connectionId));
	const instructionBytes = $derived(new TextEncoder().encode(instructions).length);
	const overCap = $derived(instructionBytes > INSTRUCTION_CAP);
	const askCount = $derived(tools.filter((t) => t.policy === 'ask').length);
	const denyCount = $derived(tools.filter((t) => t.policy === 'deny').length);	const catalogLeft = $derived(TOOL_CATALOG.filter((t) => !tools.some((row) => row.tool === t.tool)));

	// Brain travels as a pair (provider + model) — the daemon replaces it
	// as a whole, so either change sends both.
	const brainDirty = $derived(
		(connectionId || '') !== (bot.provider ?? '') || (model || '') !== (bot.model ?? '')
	);
	const brainIncomplete = $derived(brainDirty && !(connectionId && model));
	// Only treat the computer as dirty for the shapes v1 can express.
	const computerSeed = $derived(bot.computer ?? 'none');
	const computerDirty = $derived(
		computer !== computerSeed &&
			(bot.computer == null || bot.computer === 'local' || bot.computer === 'none')
	);
	const toolsDirty = $derived.by(() => {
		const orig = bot.tools ?? [];
		if (orig.length !== tools.length) return true;
		return tools.some((t, i) => t.tool !== orig[i]?.tool || t.policy !== orig[i]?.policy);
	});

	// Only changed fields travel: /api/state does not return instructions
	// or tools yet, so untouched fields must never be PATCHed.
	const dirtyPayload = $derived.by(() => {
		const p: PatchBotPayload = {};
		if (name.trim() && name.trim() !== bot.name) p.name = name.trim();
		if (color !== (bot.color ?? SWATCHES[0]!.value)) p.color = color;
		if (instructions !== (bot.instructions ?? '')) p.instructions = instructions;
		if (brainDirty) {
			p.provider = connectionId;
			p.model = model;
		}
		if (computerDirty) {
			p.computer = computer;
			if (computer === 'local' && workdir.trim()) p.workdir = workdir.trim();
		}
		if (toolsDirty) p.tools = tools.map((t) => ({ tool: t.tool, policy: t.policy }));
		return p;
	});
	const dirtyCount = $derived(Object.keys(dirtyPayload).length);
	const canSave = $derived(dirtyCount > 0 && !overCap && !brainIncomplete && !saving);
	const saveHint = $derived(
		brainIncomplete
			? 'Choose a model for the new provider connection.'
			: ''
	);

	// Live cadence preview for the new-routine form.
	const routineSecs = $derived(parseCadence(routineCadence));
	const routinePreview = $derived(routineSecs !== null ? fmtCadence(routineSecs) : '');
	const canAddRoutine = $derived(routineLabel.trim().length > 0 && routineSecs !== null && routineSecs > 0);

	function setConnection(id: string): void {
		connectionId = id;
		// The model belongs to the connection; clear it when the new
		// connection demonstrably does not serve it.
		const next = llmConnections.find((c) => c.id === id);
		if (model && next?.models && next.models.length > 0 && !next.models.includes(model)) {
			model = '';
		}
	}

	function addToolRow(): void {
		const tool = newTool || catalogLeft[0]?.tool;
		if (!tool || tools.some((t) => t.tool === tool)) return;
		tools = [...tools, { tool, policy: 'auto' }];
		newTool = '';
	}

	function removeToolRow(tool: string): void {
		tools = tools.filter((t) => t.tool !== tool);
	}

	async function save(): Promise<void> {
		if (!canSave) return;
		saving = true;
		formError = null;
		const updated = await store.saveBot(bot.id, dirtyPayload);
		saving = false;
		if (!updated) {
			formError = store.lastError ?? 'Could not save the settings.';
			return;
		}
		seed(updated);
		savedFlash = true;
	}

	async function addRoutine(): Promise<void> {
		if (!canAddRoutine || routineSecs === null) return;
		const ok = await store.addRoutine(bot.id, routineLabel.trim(), routineSecs);
		if (ok) {
			routineLabel = '';
			routineCadence = '';
		}
	}

	function back(): void {
		store.screen = 'chat';
	}
</script>

<main class="main main-scroll">
	<form class="page" onsubmit={(e) => {
		e.preventDefault();
		void save();
	}}>
		<div class="page-id">
			<span class="tn">{bot.name}</span>
			<span class="sep" aria-hidden="true">·</span>
			<span>{catervaName || '—'}</span>
			<span class="sep" aria-hidden="true">·</span>
			<span>settings</span>
			<span class="sep" aria-hidden="true">·</span>
			<button class="linklike" type="button" onclick={back}>back to chat</button>
		</div>

		<section class="sec" aria-labelledby="s-persona">
			<h2 id="s-persona">Persona</h2>
			<div class="card">
				<div class="field">
					<label for="bot-name">Name</label>
					<input id="bot-name" type="text" bind:value={name} />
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
					<label for="bot-instr">Instructions</label>
					<textarea id="bot-instr" rows="5" bind:value={instructions}></textarea>
					<p class="hint" class:over={overCap}>{instructionBytes} / {INSTRUCTION_CAP} bytes</p>
				</div>
			</div>
		</section>

		<section class="sec" aria-labelledby="s-brain">
			<h2 id="s-brain">Brain</h2>
			<div class="card">
				<div class="field">
					<label for="prov">Provider connection</label>
					<select
						id="prov"
						value={connectionId}
						onchange={(e) => setConnection((e.currentTarget as HTMLSelectElement).value)}
					>
						{#if !llmConnections.some((c) => c.id === connectionId)}
							<option value={connectionId} disabled>{connectionId || 'No connection'}</option>
						{/if}
						{#each llmConnections as c (c.id)}
							<option value={c.id}>{c.name ?? c.id}{c.models?.length ? ` (${c.models.length} models)` : ''}</option>
						{/each}
					</select>
				</div>
				<div class="field">
					<label for="model">Model</label>
					<div class="inline">
						<input class="grow mono" id="model" type="text" value={model || 'Not chosen yet'} readonly />
						<button class="btn" type="button" onclick={() => (pickerOpen = true)}>Change model…</button>
					</div>
					<p class="hint">Lists only the models of {bot.name}'s own provider connections</p>
				</div>
				<div class="field">
					<label for="runtime">Runtime</label>
					<select id="runtime" disabled>
						<option selected>chepi — own harness (default)</option>
						<option disabled>delegated — pi/gentle-shell (v3)</option>
						<option disabled>delegated — opencode (v3)</option>
					</select>
				</div>
			</div>
		</section>

		<section class="sec" aria-labelledby="s-tools">
			<h2 id="s-tools">Tools · {tools.length} enabled{askCount ? `, ${askCount} ask${askCount > 1 ? '' : 's'}` : ''}{denyCount ? `, ${denyCount} denied` : ''}</h2>
			<div class="card flush">
				{#if tools.length}
					<table class="tbl">
						<thead>
							<tr><th scope="col">Tool</th><th scope="col" class="col-perm">Permission</th><th scope="col" class="col-on"></th></tr>
						</thead>
						<tbody>
							{#each tools as row, i (row.tool)}
								{@const desc = TOOL_CATALOG.find((t) => t.tool === row.tool)?.desc}
								<tr>
									<td>
										<span class="tname">{row.tool}</span>
										{#if desc}<span class="tdesc">{desc}</span>{/if}
									</td>
									<td class="col-perm">
										<label class="visually-hidden" for="p-{row.tool}">{row.tool} permission</label>
										<select
											id="p-{row.tool}"
											value={row.policy}
											onchange={(e) => {
												const policy = (e.currentTarget as HTMLSelectElement).value as ToolPolicy;
												tools = tools.map((t, j) => (j === i ? { ...t, policy } : t));
											}}
										>
											{#each POLICIES as p (p)}
												<option value={p}>{p}</option>
											{/each}
										</select>
									</td>
									<td class="col-on">
										<button class="del" type="button" aria-label="Remove {row.tool}" title="Remove {row.tool}" onclick={() => removeToolRow(row.tool)}>✕</button>
									</td>
								</tr>
							{/each}
						</tbody>
					</table>
				{:else}
					<p class="tbl-empty">No tools yet — add one from the catalog below.</p>
				{/if}
			</div>
			{#if catalogLeft.length}
				<div class="inline">
					<label class="visually-hidden" for="add-tool">Add a tool</label>
					<select id="add-tool" bind:value={newTool} style="width:auto; min-width:180px">
						<option value="" disabled selected>Add a tool…</option>
						{#each catalogLeft as t (t.tool)}
							<option value={t.tool}>{t.tool}</option>
						{/each}
					</select>
					<button class="btn small" type="button" onclick={addToolRow}>Add tool</button>
				</div>
			{/if}
			<p class="faint">Every auto-approved execution goes to the audit log.</p>
		</section>

		<section class="sec" aria-labelledby="s-routines">
			<h2 id="s-routines">Routines</h2>
			<div class="card flush">
				{#if store.routinesFor(bot.id).length}
					<table class="tbl">
						<thead>
							<tr><th scope="col">Routine</th><th scope="col">Schedule</th><th scope="col" class="col-on">On</th></tr>
						</thead>
						<tbody>
							{#each store.routinesFor(bot.id) as r (r.id)}
								<tr>
									<td><span class="tname plain">{r.label}</span></td>
									<td class="mono muted">{fmtCadence(r.every_secs)}</td>
									<td class="col-on">
										<button
											class="switch"
											role="switch"
											aria-checked={r.enabled}
											aria-label="{r.label} on/off"
											type="button"
											onclick={() => store.toggleRoutine(bot.id, r)}
										></button>
									</td>
								</tr>
							{/each}
						</tbody>
					</table>
				{:else}
					<p class="tbl-empty">No routines yet — the first one is due as soon as it is on.</p>
				{/if}
			</div>
			<div class="card">
				<div class="inline">
					<div class="field grow">
						<label for="routine-label">Label</label>
						<input id="routine-label" type="text" placeholder="e.g. Morning brief" bind:value={routineLabel} />
					</div>
					<div class="field grow">
						<label for="routine-cadence">Every (seconds)</label>
						<input id="routine-cadence" class="mono" type="text" inputmode="numeric" placeholder="3600" bind:value={routineCadence} />
					</div>
				</div>
				<p class="hint">
					3600 = every hour · 86400 = every day · shorthand works too (30m, 2h, 1d){routinePreview ? ` · this one: ${routinePreview}` : ''}
				</p>
				<div>
					<button class="btn small" type="button" onclick={() => void addRoutine()} disabled={!canAddRoutine}>New routine</button>
				</div>
			</div>
		</section>

		<section class="sec" aria-labelledby="s-computer">
			<h2 id="s-computer">Computer</h2>
			<div class="choices" role="radiogroup" aria-labelledby="s-computer">
				<label class="choice">
					<input type="radio" name="settings-computer" value="local" bind:group={computer} />
					<span>
						<span class="ctitle">Local directory</span>
						<span class="cdesc">Tools run on this machine inside one directory. This is the security boundary.</span>
					</span>
				</label>
				{#if computer === 'local'}
					<div class="card" style="gap: 10px">
						<div class="field">
							<label for="bot-workdir">Workdir</label>
							<input class="mono" id="bot-workdir" type="text" placeholder="~/" bind:value={workdir} />
						</div>
					</div>
				{/if}
				<label class="choice">
					<input type="radio" name="settings-computer" value="none" bind:group={computer} />
					<span>
						<span class="ctitle">No computer</span>
						<span class="cdesc">Converses, reads its library and fetches the web through chepi. No files, no shell.</span>
					</span>
				</label>
				<label class="choice later">
					<input type="radio" name="settings-computer" disabled />
					<span>
						<span class="ctitle">Container <span class="tag">v3</span></span>
						<span class="cdesc">Isolated container on the devbox.</span>
					</span>
				</label>
			</div>
		</section>

		{#if formError}<p class="form-error">{formError}</p>{/if}

		<div class="actions">
			<button class="btn accent" type="submit" disabled={!canSave}>Save changes{dirtyCount ? ` (${dirtyCount})` : ''}</button>
			<button class="btn" type="button" onclick={back}>Back to chat</button>
			{#if overCap}<span class="faint over">Save is off: instructions are {instructionBytes} / {INSTRUCTION_CAP} bytes.</span>{/if}
			{#if saveHint && !overCap}<span class="faint">{saveHint}</span>{/if}
			{#if savedFlash}<span class="faint ok">Saved.</span>{/if}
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
