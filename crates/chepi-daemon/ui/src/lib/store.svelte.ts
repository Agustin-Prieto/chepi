import { api, ApiError, type CreateBotPayload, type CreateConnectionPayload, type PatchBotPayload } from './api';
import {
	asArray,
	asNumber,
	asRecord,
	asString,
	nextKey,
	optString,
	optTime,
	parseAudit,
	parseBot,
	parseConnection,
	parseQuestion,
	parseRoutine,
	parseRun,
	parseState,
	parseUsage,
	parseUsageTotals,
	parseWork,
	parseWorkDetail
} from './parsers';
import { fmtUsageLine } from './format';
import { connectSSE, type SseHandle } from './sse';
import type {
	AppState,
	AuditRow,
	Bot,
	Connection,
	ConnectionTestResult,
	Decision,
	Entry,
	Question,
	Routine,
	RunRow,
	SSEEvent,
	ToolCall,
	ToolStatus,
	WorkDetail
} from './types';

// ── Store ───────────────────────────────────────────────────

export type Screen = 'chat' | 'create-bot' | 'bot-settings' | 'activity' | 'transcript' | 'connections';
export type SseState = 'connecting' | 'open' | 'reconnecting';

class AppStore {
	data: AppState = $state({ bots: [], catervas: [], running_works: [], usage_today: {} });
	loaded = $state(false);
	activeBotId = $state<string | null>(null);
	screen = $state<Screen>('chat');
	createCatervaId = $state<string | null>(null);
	connections = $state<Connection[]>([]);
	runs = $state<RunRow[]>([]);
	audit = $state<AuditRow[]>([]);
	activityLoaded = $state(false);
	activityLoading = $state(false);
	activeWorkId = $state<string | null>(null);
	workDetail = $state<WorkDetail | null>(null);
	workDetailLoading = $state(false);
	workDetailError = $state<string | null>(null);
	narrow = $state(false);
	drawerOpen = $state(false);
	needsToken = $state(false);
	sending = $state(false);
	sseStatus = $state<SseState>('connecting');
	lastError = $state<string | null>(null);
	timelines: Record<string, Entry[]> = $state({});
	routines: Record<string, Routine[]> = $state({});
	routinesLoaded: Record<string, boolean> = $state({});
	routinesLoading = $state(false);

	#sse: SseHandle | null = null;
	/** Questions this client answered with "always": the card lingers briefly
	 * to confirm the persisted trust, so the SSE answer event must not drop it. */
	#alwaysAnswered = new Set<string>();

	get activeBot(): Bot | undefined {
		return this.data.bots.find((b) => b.id === this.activeBotId);
	}

	isRunning(botId: string): boolean {
		return this.data.running_works.some((w) => w.bot_id === botId);
	}

	runningFor(botId: string): { id: string; title?: string | null; started_at?: string | null }[] {
		return this.data.running_works.filter((w) => w.bot_id === botId);
	}

	entries(botId: string): Entry[] {
		return this.timelines[botId] ?? [];
	}

	#push(botId: string, entry: Entry): void {
		const list = this.timelines[botId] ?? [];
		list.push(entry);
		this.timelines[botId] = list;
	}

	#patchEntry(botId: string, key: string, patch: (entry: Entry) => void): void {
		const list = this.timelines[botId];
		if (!list) return;
		const found = list.find((e) => e.key === key);
		if (found) {
			patch(found);
			this.timelines[botId] = [...list];
		}
	}

	#dropEntry(botId: string, predicate: (e: Entry) => boolean): void {
		const list = this.timelines[botId];
		if (!list) return;
		const next = list.filter((e) => !predicate(e));
		if (next.length !== list.length) this.timelines[botId] = next;
	}

	/** Push a question card unless that question id is already on the timeline. */
	#pushQuestion(q: Question): void {
		if (!q.bot_id) return;
		const list = this.timelines[q.bot_id] ?? [];
		if (list.some((e) => e.kind === 'question' && e.question.id === q.id)) return;
		this.#push(q.bot_id, { key: `question-${q.id}`, kind: 'question', id: q.id, question: q });
	}

	// Boot: load state once, then keep the SSE stream alive.
	async boot(): Promise<void> {
		this.#sse?.stop();
		this.sseStatus = 'connecting';
		await this.load();
		this.#sse = connectSSE(
			'/api/events',
			(ev) => this.onEvent(ev),
			(s) => {
				this.sseStatus = s;
				if (s === 'reconnecting') void this.load();
			}
		);
	}

	async load(): Promise<void> {
		try {
			const raw = await api.state();
			this.data = parseState(raw);
			this.loaded = true;
			this.lastError = null;
			if (!this.activeBotId || !this.data.bots.some((b) => b.id === this.activeBotId)) {
				this.activeBotId = this.data.bots[0]?.id ?? null;
			}
			// Restore the paused permission cards (S1): each open question from
			// the state re-renders its card; already-delivered ones are skipped.
			for (const q of this.data.questions ?? []) this.#pushQuestion(q);
		} catch (err) {
			if (err instanceof ApiError && err.status === 401) {
				this.needsToken = true;
				return;
			}
			this.lastError = err instanceof Error ? err.message : String(err);
		}
	}

	async ensureConnections(): Promise<void> {
		if (this.connections.length) return;
		try {
			const raw = await api.connections();
			this.connections = asArray(raw, parseConnection);
		} catch (err) {
			if (err instanceof ApiError && err.status === 401) this.needsToken = true;
		}
	}

	/** Add a connection (the key travels only in the POST body), then reload the list. */
	async createConnection(payload: CreateConnectionPayload): Promise<boolean> {
		try {
			await api.createConnection(payload);
			const raw = await api.connections();
			this.connections = asArray(raw, parseConnection);
			this.lastError = null;
			return true;
		} catch (err) {
			if (err instanceof ApiError && err.status === 401) this.needsToken = true;
			else this.lastError = err instanceof Error ? err.message : String(err);
			return false;
		}
	}

	/** POST /api/connections/:id/test → {ok, provider, error}; null on a transport failure. */
	async testConnection(id: string): Promise<ConnectionTestResult | null> {
		try {
			const res = await api.testConnection(id);
			const r = asRecord(res);
			this.lastError = null;
			return {
				ok: r['ok'] === true,
				provider: optString(r['provider']),
				error: optString(r['error'])
			};
		} catch (err) {
			if (err instanceof ApiError && err.status === 401) this.needsToken = true;
			else this.lastError = err instanceof Error ? err.message : String(err);
			return null;
		}
	}

	selectBot(id: string): void {
		this.activeBotId = id;
		this.screen = 'chat';
		if (this.narrow) this.drawerOpen = false;
	}

	openCreateBot(catervaId: string | null): void {
		this.createCatervaId = catervaId;
		this.screen = 'create-bot';
		if (this.narrow) this.drawerOpen = false;
	}

	openBotSettings(botId?: string): void {
		if (botId) this.activeBotId = botId;
		this.screen = 'bot-settings';
		if (this.narrow) this.drawerOpen = false;
	}

	openActivity(): void {
		this.screen = 'activity';
		if (this.narrow) this.drawerOpen = false;
		void this.refreshActivity();
	}

	openConnections(): void {
		this.screen = 'connections';
		if (this.narrow) this.drawerOpen = false;
		void this.ensureConnections();
	}

	openTranscript(workId: string): void {
		this.activeWorkId = workId;
		this.screen = 'transcript';
		if (this.narrow) this.drawerOpen = false;
		void this.loadWork(workId);
	}

	/** Back to the timeline of the run's bot (the transcript's back link). */
	backToTimeline(): void {
		const botId = this.workDetail?.bot_id;
		if (botId && this.data.bots.some((b) => b.id === botId)) this.activeBotId = botId;
		this.screen = 'chat';
		this.workDetail = null;
		this.workDetailError = null;
		if (this.narrow) this.drawerOpen = false;
	}

	botName(id?: string | null): string {
		if (!id) return '';
		return this.data.bots.find((b) => b.id === id)?.name ?? id;
	}

	// ── Activity (GET /api/runs, /api/audit, /api/usage) ─────

	async refreshActivity(): Promise<void> {
		if (this.activityLoading) return;
		this.activityLoading = true;
		try {
			const [runs, audit, usage] = await Promise.all([api.runs(), api.audit(), api.usageToday()]);
			this.runs = asArray(runs, parseRun);
			this.audit = asArray(audit, parseAudit);
			this.data.usage_today = { ...this.data.usage_today, ...parseUsage(usage) };
			this.activityLoaded = true;
			this.lastError = null;
		} catch (err) {
			if (err instanceof ApiError && err.status === 401) this.needsToken = true;
			else this.lastError = err instanceof Error ? err.message : String(err);
		} finally {
			this.activityLoading = false;
		}
	}

	// ── Work transcript (GET /api/works/:id) ─────────────────

	async loadWork(id: string): Promise<void> {
		this.workDetailLoading = true;
		this.workDetailError = null;
		try {
			const raw = await api.work(id);
			this.workDetail = parseWorkDetail(raw, id);
			this.lastError = null;
		} catch (err) {
			if (err instanceof ApiError && err.status === 401) {
				this.needsToken = true;
			} else {
				this.workDetailError = err instanceof Error ? err.message : String(err);
			}
		} finally {
			this.workDetailLoading = false;
		}
	}

	// ── Bot settings (PATCH /api/bots/:id) ──────────────────

	async saveBot(id: string, payload: PatchBotPayload): Promise<Bot | null> {
		try {
			const raw = await api.patchBot(id, payload);
			const updated = parseBot(asRecord(raw)['bot'] ?? raw, 0);
			const prev = this.data.bots.find((b) => b.id === id);
			// The PATCH response echoes persona/brain but not instructions or
			// tools, so keep prior knowledge and overlay what was sent.
			const merged: Bot = {
				...(prev ?? updated),
				...updated,
				instructions: updated.instructions ?? (payload.instructions ?? prev?.instructions),
				tools: updated.tools ?? (payload.tools ?? prev?.tools)
			};
			this.data.bots = this.data.bots.map((b) => (b.id === id ? merged : b));
			this.lastError = null;
			return merged;
		} catch (err) {
			if (err instanceof ApiError && err.status === 401) this.needsToken = true;
			else this.lastError = err instanceof Error ? err.message : String(err);
			return null;
		}
	}

	// ── Routines (GET/POST /api/routines, PATCH /api/routines/:id) ──

	routinesFor(botId: string): Routine[] {
		return this.routines[botId] ?? [];
	}

	async ensureRoutines(botId: string): Promise<void> {
		if (!botId || this.routinesLoading) return;
		this.routinesLoading = true;
		try {
			const raw = await api.routines(botId);
			this.routines = { ...this.routines, [botId]: asArray(raw, (item, i) => parseRoutine(item, i, botId)) };
			this.routinesLoaded = { ...this.routinesLoaded, [botId]: true };
			this.lastError = null;
		} catch (err) {
			if (err instanceof ApiError && err.status === 401) this.needsToken = true;
			else this.lastError = err instanceof Error ? err.message : String(err);
		} finally {
			this.routinesLoading = false;
		}
	}

	/** Optimistic toggle with rollback when the PATCH fails. */
	async toggleRoutine(botId: string, routine: Routine): Promise<void> {
		const next = !routine.enabled;
		this.routines = {
			...this.routines,
			[botId]: this.routinesFor(botId).map((r) => (r.id === routine.id ? { ...r, enabled: next } : r))
		};
		try {
			const raw = await api.patchRoutine(routine.id, { enabled: next });
			const updated = parseRoutine(raw, 0, botId);
			this.routines = {
				...this.routines,
				[botId]: this.routinesFor(botId).map((r) => (r.id === routine.id ? { ...updated, enabled: next } : r))
			};
			this.lastError = null;
		} catch (err) {
			// Rollback to the previous toggle state.
			this.routines = {
				...this.routines,
				[botId]: this.routinesFor(botId).map((r) => (r.id === routine.id ? { ...r, enabled: !next } : r))
			};
			if (err instanceof ApiError && err.status === 401) this.needsToken = true;
			else this.lastError = err instanceof Error ? err.message : String(err);
		}
	}

	/** Add a routine, then refresh the list so ids/last_run come from the daemon. */
	async addRoutine(botId: string, label: string, everySecs: number, enabled = true): Promise<boolean> {
		try {
			await api.createRoutine({ bot_id: botId, label, every_secs: everySecs, enabled });
			const raw = await api.routines(botId);
			this.routines = { ...this.routines, [botId]: asArray(raw, (item, i) => parseRoutine(item, i, botId)) };
			this.routinesLoaded = { ...this.routinesLoaded, [botId]: true };
			this.lastError = null;
			return true;
		} catch (err) {
			if (err instanceof ApiError && err.status === 401) this.needsToken = true;
			else this.lastError = err instanceof Error ? err.message : String(err);
			return false;
		}
	}

	async send(bot: Bot, content: string): Promise<void> {
		this.sending = true;
		const assistantsBefore = this.entries(bot.id).filter(
			(e) => e.kind === 'message' && e.role === 'assistant'
		).length;
		this.#push(bot.id, {
			key: nextKey('msg'),
			kind: 'message',
			id: nextKey('user'),
			role: 'user',
			content,
			at: new Date().toISOString()
		});
		try {
			const res = await api.chat(bot.id, content);
			// If the stream already delivered the reply (deltas or
			// message.done), the timeline has it; append the synchronous body
			// only when the turn produced no assistant entry at all. The work
			// id is stored on the entry so late SSE events can reconcile with it.
			const text = optString(asRecord(res['message'])?.['content']);
			const workId = optString(res['work_id']) ?? optString(asRecord(res['message'])?.['id']);
			const streaming = this.entries(bot.id).some(
				(e) => e.kind === 'message' && e.role === 'assistant' && e.streaming
			);
			const assistantsAfter = this.entries(bot.id).filter(
				(e) => e.kind === 'message' && e.role === 'assistant'
			).length;
			if (text && !streaming && assistantsAfter === assistantsBefore) {
				this.#push(bot.id, {
					key: nextKey('msg'),
					kind: 'message',
					id: workId ?? nextKey('assistant'),
					role: 'assistant',
					content: text
				});
			}
		} catch (err) {
			if (err instanceof ApiError && err.status === 401) {
				this.needsToken = true;
				return;
			}
			const message = err instanceof Error ? err.message : String(err);
			this.lastError = message;
			// The failure is visible in the chat itself (S4): a failed send
			// never looks delivered.
			this.#push(bot.id, {
				key: nextKey('err'),
				kind: 'error',
				id: nextKey('error'),
				text: message
			});
		} finally {
			this.sending = false;
		}
	}

	async answerQuestion(question: Question, decision: Decision): Promise<void> {
		if (decision === 'always') this.#alwaysAnswered.add(question.id);
		try {
			await api.answer(question.id, decision);
			if (decision === 'always') {
				// S2: "always" persisted the tool policy as auto. Mark the card
				// so it shows the trust note, refresh the state (bot settings
				// reads the bot from here), and remove the card shortly after.
				this.#markTrusted(question.bot_id, question.id);
				void this.load();
				setTimeout(() => {
					this.#alwaysAnswered.delete(question.id);
					this.#dropEntry(question.bot_id, (e) => e.kind === 'question' && e.question.id === question.id);
				}, 2500);
			} else {
				this.#dropEntry(question.bot_id, (e) => e.kind === 'question' && e.question.id === question.id);
			}
			this.lastError = null;
		} catch (err) {
			this.#alwaysAnswered.delete(question.id);
			if (err instanceof ApiError && err.status === 401) this.needsToken = true;
			else this.lastError = err instanceof Error ? err.message : String(err);
		}
	}

	#markTrusted(botId: string, id: string): void {
		const list = this.timelines[botId];
		const found = list?.find((e) => e.kind === 'question' && e.question.id === id);
		if (found && found.kind === 'question' && list) {
			found.trusted = true;
			this.timelines[botId] = [...list];
		}
	}

	async createBot(payload: CreateBotPayload): Promise<Bot | null> {
		try {
			const raw = await api.createBot(payload);
			const created = parseBot(asRecord(raw)['bot'] ?? raw, 0);
			await this.load();
			if (created.id) this.selectBot(created.id);
			return created;
		} catch (err) {
			if (err instanceof ApiError && err.status === 401) this.needsToken = true;
			else this.lastError = err instanceof Error ? err.message : String(err);
			return null;
		}
	}

	// ── SSE event application ───────────────────────────────

	onEvent(ev: SSEEvent): void {
		const type = asString(ev['type']);
		const botId = optString(ev['bot_id']) ?? optString(ev['botId']) ?? '';
		const payload = asRecord(ev['data'] ?? ev['payload'] ?? ev);
		switch (type) {
			case 'message.delta': {
				if (!botId) return;
				const workId = optString(ev['work_id']) ?? optString(payload['work_id']);
				const text = optString(ev['delta']) ?? optString(ev['text']) ?? optString(payload['delta']) ?? optString(payload['text']) ?? '';
				if (!text) return;
				const list = this.timelines[botId] ?? [];
				const streaming = [...list].reverse().find((e) => e.kind === 'message' && e.role === 'assistant' && e.streaming);
				if (streaming) {
					this.#patchEntry(botId, streaming.key, (e) => {
						if (e.kind === 'message') e.content += text;
					});
				} else if (workId && list.some((e) => e.kind === 'message' && e.id === workId)) {
					// The turn's reply already landed (the synchronous POST body
					// resolved before the stream): the deltas add nothing.
					return;
				} else {
					this.#push(botId, {
						key: nextKey('msg'),
						kind: 'message',
						id: workId ?? nextKey('assistant'),
						role: 'assistant',
						content: text,
						streaming: true
					});
				}
				return;
			}
			case 'message.done': {
				if (!botId) return;
				const workId = optString(ev['work_id']) ?? optString(payload['work_id']);
				const msg = asRecord(ev['message'] ?? payload['message']);
				const full = optString(msg['content']);
				const list = this.timelines[botId] ?? [];
				const streaming = [...list].reverse().find((e) => e.kind === 'message' && e.role === 'assistant' && e.streaming);
				if (streaming) {
					this.#patchEntry(botId, streaming.key, (e) => {
						if (e.kind === 'message') {
							e.streaming = false;
							if (full) e.content = full;
						}
					});
				} else {
					// No streaming entry: reconcile with a synchronous reply
					// already in the timeline for this work instead of pushing a
					// second copy of the same message.
					const existing = workId
						? [...list].reverse().find((e) => e.kind === 'message' && e.id === workId)
						: undefined;
					if (existing) {
						this.#patchEntry(botId, existing.key, (e) => {
							if (e.kind === 'message') {
								e.streaming = false;
								if (full) e.content = full;
							}
						});
					} else if (full) {
						this.#push(botId, {
							key: nextKey('msg'),
							kind: 'message',
							id: optString(msg['id']) ?? workId ?? nextKey('assistant'),
							role: 'assistant',
							content: full
						});
					}
				}
				return;
			}
			case 'tool.started': {
				if (!botId) return;
				const t = parseTool(asRecord(ev['tool'] ?? payload['tool'] ?? payload), 'running');
				this.#push(botId, { key: nextKey('tool'), kind: 'tool', id: t.id, name: t.name, arg: t.arg, status: t.status });
				return;
			}
			case 'tool.finished': {
				if (!botId) return;
				const t = parseTool(asRecord(ev['tool'] ?? payload['tool'] ?? payload), 'ok');
				const list = this.timelines[botId] ?? [];
				let idx = -1;
				for (let i = list.length - 1; i >= 0; i--) {
					const e = list[i];
					if (e && e.kind === 'tool' && (e.id === t.id || (e.name === t.name && e.status === 'running'))) {
						idx = i;
						break;
					}
				}
				if (idx >= 0) {
					this.#patchEntry(botId, list[idx]!.key, (e) => {
						if (e.kind === 'tool') {
							e.status = t.status;
							e.result = t.result ?? e.result;
							e.ms = t.ms ?? e.ms;
						}
					});
				} else {
					this.#push(botId, { key: nextKey('tool'), kind: 'tool', id: t.id, name: t.name, arg: t.arg, status: t.status, result: t.result, ms: t.ms });
				}
				return;
			}
			case 'question.created': {
				const q = parseQuestion(asRecord(ev['question'] ?? payload['question'] ?? ev), botId);
				if (q) this.#pushQuestion(q);
				return;
			}
			case 'question.answered': {
				const id = optString(ev['id']) ?? optString(payload['id']) ?? optString(payload['question_id']);
				if (!id) return;
				// An "always" answered here keeps its card for the trust note;
				// answerQuestion removes it once the note has been shown.
				if (this.#alwaysAnswered.has(id)) return;
				for (const bot of this.data.bots) {
					this.#dropEntry(bot.id, (e) => e.kind === 'question' && e.question.id === id);
				}
				return;
			}
			case 'work.started': {
				if (!botId) return;
				const w = parseWork(ev, 0);
				if (!this.data.running_works.some((x) => x.id === w.id)) {
					this.data.running_works = [...this.data.running_works, { ...w, bot_id: botId }];
				}
				return;
			}
			case 'work.finished': {
				const w = parseWork(ev, 0);
				const finishedId = optString(ev['id']) ?? optString(payload['id']);
				const target = botId || w.bot_id;
				this.data.running_works = this.data.running_works.filter((x) =>
					finishedId ? x.id !== finishedId : !(target && x.bot_id === target)
				);
				const result = asRecord(ev['result'] ?? payload['result'] ?? ev);
				const text = optString(result['summary']) ?? optString(result['text']) ?? optString(result['output']);
				const origin = optString(ev['origin']) ?? 'work';
				// A bot-to-bot work carries its sender (S5); parse defensively on
				// the event payload and the result object.
				const from =
					optString(ev['from']) ?? optString(ev['from_bot']) ??
					optString(result['from']) ?? optString(result['from_bot']);
				const status = optString(result['status']);
				const at =
					optTime(ev['at']) ??
					optTime(ev['finished_at']) ??
					optTime(ev['time']) ??
					optTime(payload['at']) ??
					optTime(payload['finished_at']) ??
					optTime(result['at']) ??
					optTime(result['finished_at']);
				// A finished chat turn is already rendered as its assistant reply
				// (message.done); a work card repeating the same text would show the
				// reply twice. Failed turns keep the card: they have no reply.
				if (target && text && !(origin === 'chat' && status !== 'failed')) {
					// work.finished carries the run's usage summary as an object
					// (step 6); a plain string stays a plain string.
					const usageRaw = result['usage'];
					const usageTotals = parseUsageTotals(usageRaw);
					this.#push(target, {
						key: nextKey('work'),
						kind: 'work',
						id: w.id,
						work: {
							id: w.id,
							bot_id: target,
							origin,
							from,
							title: optString(ev['title']) ?? optString(result['title']) ?? w.title ?? undefined,
							text,
							usage: usageTotals ? fmtUsageLine(usageTotals) : (optString(usageRaw) ?? undefined),
							usage_totals: usageTotals,
							at
						}
					});
				}
				return;
			}
			case 'usage.updated': {
				const usage = parseUsage(ev['usage'] ?? payload['usage'] ?? payload);
				this.data.usage_today = { ...this.data.usage_today, ...usage };
				// The Activity screen keeps its runs/audit fresh after every run.
				if (this.screen === 'activity') void this.refreshActivity();
				return;
			}
			case 'bot.status': {
				const id = optString(ev['id']) ?? optString(payload['id']) ?? botId;
				const enabled = typeof ev['enabled'] === 'boolean' ? ev['enabled'] : typeof payload['enabled'] === 'boolean' ? (payload['enabled'] as boolean) : undefined;
				const status = optString(ev['status']) ?? optString(payload['status']);
				this.data.bots = this.data.bots.map((b) => (b.id === id ? { ...b, enabled: enabled ?? b.enabled, status: status ?? b.status } : b));
				return;
			}
			default:
				// Unknown event types are ignored until the daemon defines them.
				return;
		}
	}
}

function parseTool(raw: Record<string, unknown>, fallback: ToolStatus): ToolCall & { result?: string; ms?: number } {
	return {
		id: optString(raw['id']) ?? optString(raw['call_id']) ?? 'tool',
		name: optString(raw['name']) ?? optString(raw['tool']) ?? 'tool',
		arg: optString(raw['arg']) ?? optString(raw['args']) ?? optString(raw['input']) ?? undefined,
		status: (optString(raw['status']) as ToolStatus | null) ?? fallback,
		result: optString(raw['result']) ?? optString(raw['output']) ?? undefined,
		ms: asNumber(raw['ms']) ?? asNumber(raw['duration_ms'])
	};
}

export const store = new AppStore();
