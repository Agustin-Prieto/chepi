<script lang="ts">
	import { store } from '../lib/store.svelte';
	import type { Connection, ConnectionTestResult } from '../lib/types';

	// Contextual right-sidebar tabs (artboard 07): Auth / Keychain.
	let tab = $state<'auth' | 'keychain'>('auth');

	const connections = $derived(store.connections);

	// The registered connections grouped by provider (openrouter,
	// anthropic, openai_compatible, …), one section per group.
	const groups = $derived.by(() => {
		const map = new Map<string, Connection[]>();
		for (const connection of connections) {
			const provider = connection.provider ?? 'unknown';
			const list = map.get(provider) ?? [];
			list.push(connection);
			map.set(provider, list);
		}
		return [...map.entries()].map(([provider, list]) => ({ provider, list }));
	});

	// ── Add-connection form (POST /api/connections) ──────────

	let kind = $state<'openrouter' | 'openai_compatible' | 'anthropic'>('openrouter');
	let label = $state('');
	let account = $state('default');
	let baseUrl = $state('');
	let key = $state('');
	let adding = $state(false);
	let formError = $state<string | null>(null);
	let addedFlash = $state(false);

	async function submit(e: Event): Promise<void> {
		e.preventDefault();
		if (adding) return;
		adding = true;
		formError = null;
		addedFlash = false;
		const ok = await store.createConnection({
			kind,
			label: label.trim() || kind,
			account: account.trim() || 'default',
			...(kind === 'openai_compatible' ? { base_url: baseUrl.trim() } : {}),
			...(key.trim() ? { key: key.trim() } : {})
		});
		adding = false;
		if (ok) {
			label = '';
			baseUrl = '';
			key = '';
			addedFlash = true;
		} else {
			formError = store.lastError ?? 'Could not add the connection.';
		}
	}

	// ── Test button (POST /api/connections/:id/test) ─────────

	type TestState = { loading: boolean; result: ConnectionTestResult | null; error?: string };
	let tests = $state<Record<string, TestState>>({});

	async function test(id: string): Promise<void> {
		tests = { ...tests, [id]: { loading: true, result: null } };
		const result = await store.testConnection(id);
		tests = {
			...tests,
			[id]: {
				loading: false,
				result,
				error: result ? undefined : (store.lastError ?? 'The test could not run.')
			}
		};
	}

	function testState(id: string): TestState | undefined {
		return tests[id];
	}

	function modelDesc(connection: Connection): string {
		const models = connection.models ?? [];
		if (!models.length) return 'No models pinned yet';
		if (models.length === 1) return models[0]!;
		return `${models[0]} and ${models.length - 1} more model${models.length === 2 ? '' : 's'}`;
	}
</script>

<main class="main main-scroll">
	<div class="page">
		<div class="page-id">
			<span>Connections</span>
			<span class="sep" aria-hidden="true">·</span>
			<span>{connections.length} connection{connections.length === 1 ? '' : 's'}</span>
			<span class="sep" aria-hidden="true">·</span>
			<span>keychain</span>
		</div>

		{#each groups as group (group.provider)}
			<section class="sec" aria-labelledby="g-{group.provider}">
				<h2 id="g-{group.provider}">{group.provider} · {group.list.length}</h2>
				<div class="card zero">
					{#each group.list as connection (connection.id)}
						{@const state = testState(connection.id)}
						<div class="conn">
							<div class="cinfo">
								<span class="cname">{connection.name ?? connection.id}<span class="tag">llm</span></span>
								<span class="cdesc">{modelDesc(connection)}</span>
							</div>
							<span class="cstate">
								<span
									class="dot"
									class:on={state?.result ? state.result.ok : true}
									aria-hidden="true"></span>
								{state?.result ? (state.result.ok ? 'ok' : 'error') : 'untested'}
							</span>
							<span class="ccred">Key in OS keychain</span>
							<span class="cbtns">
								<button
									class="btn small"
									type="button"
									disabled={state?.loading}
									onclick={() => test(connection.id)}>
									{state?.loading ? 'Testing…' : 'Test'}
								</button>
							</span>
							{#if state && (state.result || state.error)}
								<p class="cresult" class:ok={state.result?.ok} class:err={!state.result?.ok}>
									{#if state.result}
										{state.result.ok ? `ok · ${state.result.provider ?? 'provider'}` : `failed · ${state.result.error ?? 'unknown error'}`}
									{:else}
										{state.error}
									{/if}
								</p>
							{/if}
						</div>
					{/each}
				</div>
			</section>
		{:else}
			<section class="sec">
				<h2>No connections yet</h2>
				<div class="card"><p class="side-note">Add the first provider connection below.</p></div>
			</section>
		{/each}

		<section class="sec" aria-labelledby="g-add">
			<h2 id="g-add">Add connection</h2>
			<div class="card">
				<form onsubmit={submit}>
					<div class="field">
						<label for="conn-kind">Kind</label>
						<select id="conn-kind" bind:value={kind}>
							<option value="openrouter">openrouter</option>
							<option value="openai_compatible">openai_compatible</option>
							<option value="anthropic">anthropic</option>
						</select>
					</div>
					<div class="field">
						<label for="conn-label">Label</label>
						<input id="conn-label" type="text" bind:value={label} placeholder="e.g. OpenRouter — main" />
					</div>
					<div class="field">
						<label for="conn-account">Account</label>
						<input id="conn-account" type="text" bind:value={account} />
					</div>
					{#if kind === 'openai_compatible'}
						<div class="field">
							<label for="conn-base-url">Base URL</label>
							<input id="conn-base-url" type="text" bind:value={baseUrl} placeholder="https://…/v1" />
							<p class="hint">Required for an openai_compatible connection.</p>
						</div>
					{/if}
					<div class="field">
						<label for="conn-key">API key (optional)</label>
						<input
							id="conn-key"
							type="password"
							autocomplete="new-password"
							bind:value={key}
							placeholder="sk-…"
						/>
						<p class="hint">
							The key travels only in this POST body — it goes to the OS keychain and is never
							returned, displayed or logged.
						</p>
					</div>
					{#if formError}<p class="form-error">{formError}</p>{/if}
					{#if addedFlash}<p class="faint ok">Connection added.</p>{/if}
					<div class="actions">
						<button class="btn accent" type="submit" disabled={adding}>
							{adding ? 'Adding…' : 'Add connection'}
						</button>
					</div>
				</form>
			</div>
		</section>
	</div>
</main>

<aside class="side" aria-label="Connections context">
	<div class="tabs" role="tablist" aria-label="Connections panels">
		<button
			class="tab"
			role="tab"
			aria-selected={tab === 'auth'}
			type="button"
			onclick={() => (tab = 'auth')}>Auth</button
		>
		<button
			class="tab"
			role="tab"
			aria-selected={tab === 'keychain'}
			type="button"
			onclick={() => (tab = 'keychain')}>Keychain</button
		>
	</div>

	<div class="side-scroll">
		<div class="panel" role="tabpanel" hidden={tab !== 'auth'}>
			<section>
				<h2>How the shell authenticates</h2>
				<p class="side-note">
					The web shell talks to the chepi server with a single bearer token kept in your config.
					There is no multi-user login and no session cookie beyond the tab you opened.
				</p>
			</section>
			<section>
				<h2>Sessions</h2>
				<p class="side-note">
					Live events stream over <span class="mono">/api/events</span> (SSE). The token is checked
					on connect; nothing is cached between tabs.
				</p>
			</section>
		</div>

		<div class="panel" role="tabpanel" hidden={tab !== 'keychain'}>
			<section>
				<h2>Where keys live</h2>
				<p class="side-note">
					Provider keys and connection tokens are stored in the OS keychain. On a headless Linux box
					with no keychain, chepi falls back to a file under the state dir with
					<span class="mono">0600</span> permissions.
				</p>
			</section>
			<section>
				<h2>What is never stored</h2>
				<p class="side-note">
					Keys are never returned by the API, written to the audit log or printed into a transcript.
				</p>
			</section>
		</div>
	</div>
</aside>
