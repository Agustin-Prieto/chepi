<script lang="ts">
	import { fmtClock, fmtClockSec, fmtCost, fmtSpan, fmtTokens, fmtUsageLine } from '../lib/format';
	import { store } from '../lib/store.svelte';
	import type { ToolStatus, TranscriptRow, UsageTotals } from '../lib/types';

	// Contextual right-sidebar tabs (artboard 09): Run / Usage.
	let tab = $state<'run' | 'usage'>('run');

	const detail = $derived(store.workDetail);
	const bot = $derived(detail ? store.data.bots.find((b) => b.id === detail.bot_id) : undefined);
	const botName = $derived(detail ? (bot?.name ?? detail.bot_id) : '');
	const origin = $derived(detail?.origin ?? 'work');
	const started = $derived(detail?.started_at ?? null);

	const badge = $derived.by(() => {
		const clock = fmtClock(started);
		if (origin === 'chat') return clock ? `Chat · ${clock}` : 'Chat';
		if (origin === 'routine') return clock ? `Routine · ${clock}` : 'Routine';
		if (origin === 'work') return 'Work';
		return origin;
	});

	const computerLabel = $derived(
		bot ? `${bot.computer ?? '—'}${bot.workdir ? ` ${bot.workdir}` : ''}` : '—'
	);

	// One projection of the raw JSONL rows (S4): steps + per-call usage.
	type Step =
		| { kind: 'context' | 'reply' | 'result' | 'ask'; at?: string; text: string; ok?: boolean; err?: boolean }
		| { kind: 'tool'; at?: string; id: string; name: string; status: ToolStatus }
		| { kind: 'call'; at?: string; n: number; tokens_in: number; tokens_out: number; cost?: number };

	function num(v: unknown): number | undefined {
		return typeof v === 'number' && Number.isFinite(v) ? v : undefined;
	}

	function str(v: unknown): string | undefined {
		return typeof v === 'string' && v.length > 0 ? v : undefined;
	}

	function rowAt(row: TranscriptRow): string | undefined {
		const v = row['at'];
		if (typeof v === 'number' && Number.isFinite(v) && v > 0) {
			return new Date(v > 1e12 ? v : v * 1000).toISOString();
		}
		return str(v);
	}

	function project(rows: TranscriptRow[]): Step[] {
		const steps: Step[] = [];
		let calls = 0;
		for (const row of rows) {
			const type = str(row['type']) ?? '';
			const at = rowAt(row);
			switch (type) {
				case 'work.started': {
					steps.push({ kind: 'context', at, text: 'Run started' });
					break;
				}
				case 'message.delta': {
					const delta = str(row['delta']) ?? '';
					if (!delta) break;
					const last = steps[steps.length - 1];
					if (last && last.kind === 'reply') last.text += delta;
					else steps.push({ kind: 'reply', at, text: delta });
					break;
				}
				case 'message.done':
				case 'message': {
					const msg = (row['message'] ?? row) as TranscriptRow;
					const text = str(msg['content']) ?? str(msg['text']);
					if (!text) break;
					const last = steps[steps.length - 1];
					if (last && last.kind === 'reply') last.text = text;
					else steps.push({ kind: 'reply', at, text });
					break;
				}
				case 'tool.started': {
					const tool = (row['tool'] ?? row) as TranscriptRow;
					const name = str(tool['name']) ?? 'tool';
					steps.push({ kind: 'tool', at, id: str(tool['id']) ?? name, name, status: 'running' });
					break;
				}
				case 'tool.finished': {
					const tool = (row['tool'] ?? row) as TranscriptRow;
					const id = str(tool['id']);
					const name = str(tool['name']) ?? 'tool';
					const status: ToolStatus = str(tool['status']) === 'error' ? 'error' : 'ok';
					let found = false;
					for (let i = steps.length - 1; i >= 0; i--) {
						const step = steps[i];
						if (!step || step.kind !== 'tool') continue;
						if (id ? step.id === id : step.name === name) {
							step.status = status;
							found = true;
							break;
						}
					}
					if (!found) steps.push({ kind: 'tool', at, id: id ?? name, name, status });
					break;
				}
				case 'question.created': {
					const question = (row['question'] ?? row) as TranscriptRow;
					const tool = str(question['tool']) ?? str(row['tool']);
					const title = str(question['title']) ?? str(question['prompt']) ?? 'Permission required';
					steps.push({ kind: 'ask', at, text: tool ? `${tool}: ${title}` : title });
					break;
				}
				case 'usage': {
					calls += 1;
					steps.push({
						kind: 'call',
						at,
						n: calls,
						tokens_in: num(row['input_tokens']) ?? 0,
						tokens_out: num(row['output_tokens']) ?? 0,
						cost: num(row['cost'])
					});
					break;
				}
				case 'work.result': {
					const text = str(row['text']);
					if (text) steps.push({ kind: 'result', at, text, ok: true });
					break;
				}
				case 'work.finished': {
					const status = str(row['status']) ?? 'done';
					const text = str(row['text']);
					const last = steps[steps.length - 1];
					// work.finished repeats work.result's text on success; keep one row.
					if (text && last && last.kind === 'result' && last.text === text) break;
					steps.push({
						kind: 'result',
						at,
						text: text ?? `Run ${status}`,
						ok: status === 'done',
						err: status === 'failed'
					});
					break;
				}
				default:
					// Unknown row types are skipped until the runtime defines them.
					break;
			}
		}
		return steps;
	}

	const steps = $derived(detail ? project(detail.transcript) : []);

	// Per-call usage rows for the sidebar, plus the total (the record's usage
	// bucket when the transcript carries no usage rows yet).
	const usageCalls = $derived(
		steps.filter((step): step is Extract<Step, { kind: 'call' }> => step.kind === 'call')
	);

	const usageTotals: UsageTotals | undefined = $derived.by(() => {
		if (detail?.usage) return detail.usage;
		if (usageCalls.length) {
			return {
				tokens_in: usageCalls.reduce((sum, call) => sum + call.tokens_in, 0),
				tokens_out: usageCalls.reduce((sum, call) => sum + call.tokens_out, 0),
				cost: usageCalls.some((call) => call.cost != null)
					? usageCalls.reduce((sum, call) => sum + (call.cost ?? 0), 0)
					: undefined
			};
		}
		return undefined;
	});

	const statusClass = $derived(
		detail?.status === 'failed' ? 'fail' : detail?.status === 'running' ? 'paused' : 'ok'
	);
</script>

<main class="main main-scroll">
	<div class="page">
		<div class="page-id">
			<span class="tn">{botName || 'Work'}</span>
			<span class="sep" aria-hidden="true">·</span>
			<span>{origin}</span>
			<span class="sep" aria-hidden="true">·</span>
			<span>{detail?.id ?? store.activeWorkId}</span>
			<span class="sep" aria-hidden="true">·</span>
			<button class="linklike" type="button" onclick={() => store.backToTimeline()}>
				back to timeline
			</button>
		</div>

		{#if store.workDetailLoading && !detail}
			<div class="card"><p class="side-note">Loading the run…</p></div>
		{:else if store.workDetailError && !detail}
			<div class="card">
				<p class="form-error">{store.workDetailError}</p>
				<button class="btn small" type="button" onclick={() => store.backToTimeline()}>
					Back to the timeline
				</button>
			</div>
		{:else if detail}
			<div class="card">
				<div class="work-head">
					<span class="badge">{badge}</span>
					<h3>{detail.title ?? detail.id}</h3>
					<div class="work-meta">
						{#if fmtClockSec(started)}<span>started <b>{fmtClockSec(started)}</b></span><span aria-hidden="true">·</span>{/if}
						{#if fmtSpan(started, detail.finished_at)}
							<span><b>{fmtSpan(started, detail.finished_at)}</b></span>
							<span aria-hidden="true">·</span>
						{/if}
						<span>runtime <b>chepi</b></span>
						<span aria-hidden="true">·</span>
						<span>{computerLabel}</span>
						<span aria-hidden="true">·</span>
						{#if usageTotals}
							<span><b>{fmtUsageLine(usageTotals)}</b></span>
						{:else}
							<span>no usage recorded</span>
						{/if}
					</div>
				</div>
			</div>

			<section class="sec" aria-labelledby="g-steps">
				<h2 id="g-steps">Steps</h2>
				<div class="card zero">
					{#if steps.length}
						<ul class="steps">
							{#each steps as step, i (`${step.kind}-${i}`)}
								{@const at = fmtClockSec(step.at)}
								{#if step.kind === 'tool'}
									<li class="step tool-row">
										{#if at}<span class="t">{at}</span>{/if}
										<div class="tool">
											<button class="tool-head" type="button" disabled>
												<span class="name">{step.name}</span>
												<span
													class="status"
													class:running={step.status === 'running'}
													class:err={step.status === 'error'}>{step.status}</span
												>
											</button>
										</div>
									</li>
								{:else if step.kind === 'call'}
									<li class="step call-row">
										{#if at}<span class="t">{at}</span>{/if}
										<span class="kind">call</span>
										<span class="text muted mono">
											call {step.n} · {fmtTokens(step.tokens_in)} in · {fmtTokens(step.tokens_out)} out{step.cost
												? ` · ${fmtCost(step.cost)}`
												: ''}
										</span>
									</li>
								{:else}
									<li class="step">
										{#if at}<span class="t">{at}</span>{/if}
										<span
											class="kind"
											class:k-result={step.kind === 'result'}
											class:k-ask={step.kind === 'ask'}>{step.kind}</span
										>
										<span class="text">{step.text}</span>
									</li>
								{/if}
							{/each}
						</ul>
					{:else}
						<p class="tbl-empty pad">
							{store.workDetailLoading ? 'Loading the transcript…' : 'No transcript rows yet.'}
						</p>
					{/if}
				</div>
				<p class="faint">Stored as JSONL under the state dir; this view is a projection of the run.</p>
			</section>
		{/if}
	</div>
</main>

<aside class="side" aria-label="Run context">
	<div class="tabs" role="tablist" aria-label="Run panels">
		<button
			class="tab"
			role="tab"
			aria-selected={tab === 'run'}
			type="button"
			onclick={() => (tab = 'run')}>Run</button
		>
		<button
			class="tab"
			role="tab"
			aria-selected={tab === 'usage'}
			type="button"
			onclick={() => (tab = 'usage')}>Usage</button
		>
	</div>

	<div class="side-scroll">
		<div class="panel" role="tabpanel" hidden={tab !== 'run'}>
			{#if detail}
				<section>
					<h2>This run</h2>
					<dl class="kv">
						<dt>Status</dt>
						<dd><span class="out {statusClass}">{detail.status ?? '—'}</span></dd>
						<dt>Trigger</dt>
						<dd>{badge}</dd>
						<dt>Bot</dt>
						<dd>{botName}</dd>
						<dt>Runtime</dt>
						<dd>chepi</dd>
						<dt>Computer</dt>
						<dd>{computerLabel}</dd>
					</dl>
				</section>
				<section>
					<h2>Transcript</h2>
					<dl class="kv">
						<dt>File</dt>
						<dd>~/.local/state/chepi/works/{detail.id}.jsonl</dd>
						<dt>Lines</dt>
						<dd>{detail.transcript_lines ?? detail.transcript.length}</dd>
					</dl>
				</section>
				<section>
					<p class="side-note">
						The JSONL log is append-only and survives restarts; deleting a bot never deletes its
						transcripts.
					</p>
				</section>
			{:else}
				<p class="side-note">{store.workDetailLoading ? 'Loading…' : 'No run selected.'}</p>
			{/if}
		</div>

		<div class="panel" role="tabpanel" hidden={tab !== 'usage'}>
			<section>
				<h2>Provider calls</h2>
				{#if usageCalls.length}
					<div>
						{#each usageCalls as call (call.n)}
							<div class="call">
								<span class="cname">call {call.n}</span>
								<span class="cnum">
									{fmtTokens(call.tokens_in)} in · {fmtTokens(call.tokens_out)} out{call.cost
										? ` · ${fmtCost(call.cost)}`
										: ''}
								</span>
							</div>
						{/each}
						{#if usageTotals}
							<div class="call total">
								<span class="cname">total</span>
								<span class="cnum">{fmtUsageLine(usageTotals)}</span>
							</div>
						{/if}
					</div>
				{:else if usageTotals}
					<div>
						<div class="call total">
							<span class="cname">total</span>
							<span class="cnum">{fmtUsageLine(usageTotals)}</span>
						</div>
					</div>
				{:else}
					<p class="side-note">No provider usage recorded for this run.</p>
				{/if}
			</section>
			<section>
				<p class="side-note">One row per model call; retries after a provider error are billed as their own call.</p>
			</section>
		</div>
	</div>
</aside>
