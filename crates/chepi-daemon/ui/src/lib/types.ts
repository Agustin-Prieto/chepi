// Wire types for the chepi daemon API (T2, S2/S3).
// Shapes are defensive: every collection/field may be absent while the
// daemon is still being built, so parsing never throws on missing data.

export interface Bot {
	id: string;
	name: string;
	caterva_id: string;
	enabled?: boolean;
	color?: string;
	/** brain: provider connection id or name */
	provider?: string | null;
	/** brain: model id */
	model?: string | null;
	/** computer: 'local' | 'container' | 'devbox' | 'none' */
	computer?: string | null;
	workdir?: string | null;
	/** server-reported state label ('idle', …); running is derived here */
	status?: string | null;
	/** persona instructions (returned by /api/state once the daemon exposes them) */
	instructions?: string;
	/** enabled tools with their permission policy */
	tools?: ToolRow[];
}

export type ToolPolicy = 'auto' | 'ask' | 'deny';

export interface ToolRow {
	tool: string;
	policy: ToolPolicy;
}

export interface Routine {
	id: string;
	bot_id: string;
	label: string;
	enabled: boolean;
	/** cadence: due again this many seconds after the last run */
	every_secs: number;
	/** unix seconds of the last run, or null when it never ran */
	last_run: number | null;
}

export interface Caterva {
	id: string;
	name: string;
}

export interface RunningWork {
	id: string;
	bot_id: string;
	title?: string | null;
	started_at?: string | null;
}

export interface UsageBucket {
	runs?: number;
	cost?: number | null;
	tokens_in?: number;
	tokens_out?: number;
}

export interface UsageToday extends UsageBucket {
	/** per-bot buckets when the daemon reports them (optional this step) */
	per_bot?: Record<string, UsageBucket>;
}

export interface AppState {
	bots: Bot[];
	catervas: Caterva[];
	/** Open permission questions (`GET /api/state`, S1); absent until the daemon sends them. */
	questions?: Question[];
	running_works: RunningWork[];
	usage_today: UsageToday;
}

export interface Connection {
	id: string;
	name?: string | null;
	/** 'llm' | 'runtime' | 'computer' | 'service' */
	kind?: string | null;
	provider?: string | null;
	/** model ids this connection serves (empty → custom id only) */
	models?: string[];
}

export type Decision = 'allow_once' | 'always' | 'deny';

export type ToolStatus = 'running' | 'ok' | 'error';

export interface ToolCall {
	id: string;
	name: string;
	arg?: string;
	status: ToolStatus;
	result?: string;
	ms?: number;
}

export type QuestionKind = 'exec' | string;

export interface Question {
	id: string;
	bot_id: string;
	kind?: QuestionKind;
	title: string;
	context?: string;
	command?: string;
}

export interface WorkResult {
	id: string;
	bot_id: string;
	origin?: 'chat' | 'routine' | 'work' | 'bot' | string;
	/** sender bot id when origin is 'bot' (defensive: `from`/`from_bot`) */
	from?: string;
	title?: string;
	text?: string;
	/** e.g. '9.2k in · 640 out · $0.021' */
	usage?: string;
	/** structured usage totals carried by work.finished (step 6) */
	usage_totals?: UsageBucket;
	/** finish time as ISO (unix seconds are normalized on arrival) */
	at?: string;
}

/** One run row of `GET /api/runs` (newest first from the daemon). */
export interface RunRow {
	id: string;
	bot_id: string;
	work_id?: string | null;
	origin?: string | null;
	model?: string | null;
	started_at?: string | null;
	finished_at?: string | null;
	tokens_in?: number;
	tokens_out?: number;
	cost?: number | null;
	outcome?: string | null;
}

/** One row of `GET /api/audit`. */
export interface AuditRow {
	id: string;
	at?: string | null;
	bot?: string | null;
	what?: string | null;
	computer?: string | null;
	outcome?: string | null;
}

/** The usage summary of one run (tokens and cost). */
export interface UsageTotals {
	tokens_in?: number;
	tokens_out?: number;
	cost?: number | null;
}

/** A raw transcript row (`GET /api/works/:id`, one JSONL line each). */
export type TranscriptRow = Record<string, unknown>;

/** The `GET /api/works/:id` record + transcript (S4). */
export interface WorkDetail {
	id: string;
	bot_id: string;
	status?: string | null;
	title?: string | null;
	started_at?: string | null;
	finished_at?: string | null;
	origin?: string | null;
	/** raw JSONL rows, in order */
	transcript: TranscriptRow[];
	transcript_lines?: number | null;
	usage?: UsageTotals;
}

/** The `POST /api/connections/:id/test` response. */
export interface ConnectionTestResult {
	ok: boolean;
	provider?: string | null;
	error?: string | null;
}

export type Entry =
	| { key: string; kind: 'message'; id: string; role: 'user' | 'assistant'; content: string; at?: string; streaming?: boolean }
	| { key: string; kind: 'tool'; id: string; name: string; arg?: string; status: ToolStatus; result?: string; ms?: number }
	| { key: string; kind: 'question'; id: string; question: Question; /** true right after an "always" answer, while the trust note shows */ trusted?: boolean }
	| { key: string; kind: 'work'; id: string; work: WorkResult }
	| { key: string; kind: 'error'; id: string; text: string };

export type SSEEvent = { type: string } & Record<string, unknown>;
