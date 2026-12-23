import type {
	AppState,
	AuditRow,
	Bot,
	Connection,
	Question,
	Routine,
	RunRow,
	ToolPolicy,
	ToolRow,
	UsageToday,
	UsageTotals,
	WorkDetail
} from './types';

// ── Defensive parsing ───────────────────────────────────────

export function asRecord(v: unknown): Record<string, unknown> {
	return v && typeof v === 'object' ? (v as Record<string, unknown>) : {};
}
export function asString(v: unknown): string {
	return typeof v === 'string' ? v : '';
}
export function optString(v: unknown): string | undefined {
	return typeof v === 'string' && v.length > 0 ? v : undefined;
}
export function asNumber(v: unknown): number | undefined {
	return typeof v === 'number' && Number.isFinite(v) ? v : undefined;
}
/** A timestamp as ISO: unix seconds (or ms) are normalized, strings pass through. */
export function optTime(v: unknown): string | undefined {
	if (typeof v === 'number' && Number.isFinite(v) && v > 0) {
		return new Date(v > 1e12 ? v : v * 1000).toISOString();
	}
	return optString(v);
}
export function asArray<T>(v: unknown, map: (item: unknown, i: number) => T): T[] {
	return Array.isArray(v) ? v.map(map) : [];
}

export function parseBot(raw: unknown, i: number): Bot {
	const r = asRecord(raw);
	const id = optString(r['id']) ?? optString(r['name']) ?? `bot-${i}`;
	const tools = Array.isArray(r['tools'])
		? (r['tools'] as unknown[])
			.map((t): ToolRow | null => {
				const tr = asRecord(t);
				const name = optString(tr['tool']);
				if (!name) return null;
				const policy = optString(tr['policy']) as ToolPolicy | undefined;
				return { tool: name, policy: policy ?? 'auto' };
			})
			.filter((t): t is ToolRow => t !== null)
		: undefined;
	return {
		id,
		name: optString(r['name']) ?? id,
		caterva_id: optString(r['caterva_id']) ?? optString(r['catervaId']) ?? '',
		enabled: typeof r['enabled'] === 'boolean' ? r['enabled'] : true,
		color: optString(r['color']),
		provider: optString(r['provider']),
		model: optString(r['model']),
		computer: optString(r['computer']),
		workdir: optString(r['workdir']),
		status: optString(r['status']),
		instructions: optString(r['instructions']),
		tools
	};
}

export function parseCaterva(raw: unknown, i: number): { id: string; name: string } {
	const r = asRecord(raw);
	const id = optString(r['id']) ?? optString(r['name']) ?? `caterva-${i}`;
	return { id, name: optString(r['name']) ?? id };
}

export function parseWork(raw: unknown, i: number): { id: string; bot_id: string; title?: string | null; started_at?: string | null } {
	const r = asRecord(raw);
	return {
		id: optString(r['id']) ?? `work-${i}`,
		bot_id: optString(r['bot_id']) ?? optString(r['botId']) ?? '',
		title: optString(r['title']),
		started_at: optString(r['started_at']) ?? optString(r['startedAt'])
	};
}

export function parseUsage(raw: unknown): UsageToday {
	const r = asRecord(raw);
	const bucket = (x: unknown): UsageToday => {
		const b = asRecord(x);
		return {
			runs: asNumber(b['runs']),
			cost: typeof b['cost'] === 'number' ? b['cost'] : undefined,
			tokens_in: asNumber(b['tokens_in']),
			tokens_out: asNumber(b['tokens_out'])
		};
	};
	const usage = bucket(r);
	const perBot = asRecord(r['per_bot']);
	if (Object.keys(perBot).length) {
		usage.per_bot = Object.fromEntries(Object.entries(perBot).map(([k, v]) => [k, bucket(v)]));
	}
	return usage;
}

export function parseState(raw: unknown): AppState {
	const r = asRecord(raw);
	return {
		bots: asArray(r['bots'], parseBot),
		catervas: asArray(r['catervas'], parseCaterva),
		// Open permission questions (S1): each restores a paused card on boot.
		questions: asArray(r['questions'] ?? r['open_questions'], (item) => parseQuestion(item, '')).filter(
			(q): q is Question => q !== null && q.bot_id !== ''
		),
		running_works: asArray(r['running_works'] ?? r['runningWorks'], parseWork),
		usage_today: parseUsage(r['usage_today'] ?? r['usageToday'] ?? {})
	};
}

export function parseRoutine(raw: unknown, i: number, botId: string): Routine {
	const r = asRecord(raw);
	return {
		id: optString(r['id']) ?? `routine-${i}`,
		bot_id: optString(r['bot_id']) ?? optString(r['botId']) ?? botId,
		label: optString(r['label']) ?? optString(r['id']) ?? `routine-${i}`,
		enabled: typeof r['enabled'] === 'boolean' ? r['enabled'] : true,
		every_secs: asNumber(r['every_secs']) ?? 0,
		last_run: typeof r['last_run'] === 'number' ? r['last_run'] : null
	};
}

export function parseConnection(raw: unknown, i: number): Connection {
	const r = asRecord(raw);
	const models = Array.isArray(r['models'])
		? (r['models'] as unknown[]).filter((m): m is string => typeof m === 'string')
		: undefined;
	return {
		id: optString(r['id']) ?? `connection-${i}`,
		name: optString(r['name']),
		kind: optString(r['kind']),
		provider: optString(r['provider']),
		models
	};
}

export function parseRun(raw: unknown, i: number): RunRow {
	const r = asRecord(raw);
	return {
		id: optString(r['id']) ?? `run-${i}`,
		bot_id: optString(r['bot_id']) ?? optString(r['botId']) ?? '',
		work_id: optString(r['work_id']) ?? optString(r['workId']) ?? optString(r['work']) ?? null,
		origin: optString(r['origin']),
		model: optString(r['model']),
		started_at: optTime(r['started_at']) ?? optTime(r['startedAt']) ?? optTime(r['at']),
		finished_at: optTime(r['finished_at']) ?? optTime(r['finishedAt']),
		tokens_in: asNumber(r['tokens_in']) ?? asNumber(r['tokensIn']) ?? 0,
		tokens_out: asNumber(r['tokens_out']) ?? asNumber(r['tokensOut']) ?? 0,
		cost: typeof r['cost'] === 'number' ? r['cost'] : undefined,
		outcome: optString(r['outcome'])
	};
}

export function parseAudit(raw: unknown, i: number): AuditRow {
	const r = asRecord(raw);
	return {
		id: optString(r['id']) ?? `audit-${i}`,
		at: optTime(r['at']),
		bot: optString(r['bot']),
		what: optString(r['what']),
		computer: optString(r['computer']),
		outcome: optString(r['outcome'])
	};
}

export function parseUsageTotals(raw: unknown): UsageTotals | undefined {
	const r = asRecord(raw);
	if (!Object.keys(r).length) return undefined;
	return {
		tokens_in: asNumber(r['tokens_in']) ?? asNumber(r['tokensIn']),
		tokens_out: asNumber(r['tokens_out']) ?? asNumber(r['tokensOut']),
		cost: typeof r['cost'] === 'number' ? r['cost'] : undefined
	};
}

export function parseWorkDetail(raw: unknown, fallbackId: string): WorkDetail {
	const r = asRecord(raw);
	return {
		id: optString(r['id']) ?? fallbackId,
		bot_id: optString(r['bot_id']) ?? optString(r['botId']) ?? '',
		status: optString(r['status']),
		title: optString(r['title']),
		started_at: optTime(r['started_at']) ?? optTime(r['startedAt']),
		finished_at: optTime(r['finished_at']) ?? optTime(r['finishedAt']),
		origin: optString(r['origin']),
		transcript: asArray(r['transcript'], (row) => asRecord(row)),
		transcript_lines: asNumber(r['transcript_lines']) ?? asNumber(r['transcriptLines']),
		usage: parseUsageTotals(r['usage'])
	};
}

export function parseQuestion(raw: unknown, botId: string): Question | null {
	const r = asRecord(raw);
	const id = optString(r['id']);
	const title = optString(r['title']) ?? optString(r['prompt']) ?? 'Permission required';
	if (!id) return null;
	return {
		id,
		bot_id: optString(r['bot_id']) ?? optString(r['botId']) ?? botId,
		kind: optString(r['kind']) ?? undefined,
		title,
		context: optString(r['context']) ?? undefined,
		// The tool input travels as `command` (or `cmd`/`input` defensively).
		command: optString(r['command']) ?? optString(r['cmd']) ?? optString(r['input']) ?? undefined
	};
}

/** Single shared key counter for timeline entries (was module-local in store.svelte.ts). */
let entrySeq = 0;
export function nextKey(prefix: string): string {
	entrySeq += 1;
	return `${prefix}-${entrySeq}`;
}
