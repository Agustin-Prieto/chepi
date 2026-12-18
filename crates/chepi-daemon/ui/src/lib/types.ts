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
	origin?: 'chat' | 'routine' | 'work' | string;
	title?: string;
	text?: string;
	/** e.g. '9.2k in · 640 out · $0.021' */
	usage?: string;
	/** finish time as ISO (unix seconds are normalized on arrival) */
	at?: string;
}

export type Entry =
	| { key: string; kind: 'message'; id: string; role: 'user' | 'assistant'; content: string; at?: string; streaming?: boolean }
	| { key: string; kind: 'tool'; id: string; name: string; arg?: string; status: ToolStatus; result?: string; ms?: number }
	| { key: string; kind: 'question'; id: string; question: Question }
	| { key: string; kind: 'work'; id: string; work: WorkResult };

export type SSEEvent = { type: string } & Record<string, unknown>;
