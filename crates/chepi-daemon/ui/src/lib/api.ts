import { auth } from './auth';
import type {
	AppState,
	Connection,
	ConnectionTestResult,
	Decision,
	ToolPolicy,
	WorkResult
} from './types';

export class ApiError extends Error {
	constructor(
		readonly status: number,
		message: string
	) {
		super(message);
		this.name = 'ApiError';
	}
}

/// Requests are bounded: a hung backend surfaces as an error instead of
/// an eternal pending promise.
const REQUEST_TIMEOUT_MS = 15_000;

async function request<T>(path: string, init?: { method?: string; body?: unknown }): Promise<T> {
	const method = init?.method ?? 'GET';
	const res = await fetch(path, {
		method,
		headers: {
			...auth.headers(),
			...(init?.body !== undefined ? { 'content-type': 'application/json' } : {})
		},
		body: init?.body !== undefined ? JSON.stringify(init.body) : undefined,
		signal: AbortSignal.timeout(REQUEST_TIMEOUT_MS)
	});
	if (res.status === 401) {
		auth.fireUnauthorized();
		throw new ApiError(401, 'unauthorized');
	}
	if (!res.ok) {
		// The server's own error body ({"error": …}) is the message when it
		// sends one; the status line is the fallback.
		let message = `${method} ${path} → ${res.status}`;
		try {
			const body = (await res.json()) as { error?: string };
			if (body && typeof body.error === 'string' && body.error.length > 0) {
				message = body.error;
			}
		} catch {
			// No (or non-JSON) body: keep the status line.
		}
		throw new ApiError(res.status, message);
	}
	if (res.status === 204) return undefined as T;
	return (await res.json()) as T;
}

export interface CreateBotPayload {
	name: string;
	caterva_id: string;
	color?: string;
	instructions?: string;
	provider?: string;
	model?: string;
	computer?: string;
	workdir?: string;
}

export interface PatchBotPayload {
	name?: string;
	color?: string;
	instructions?: string;
	enabled?: boolean;
	/** brain: provider and model always travel together */
	provider?: string;
	model?: string;
	/** 'local' | 'none' (v1); a local computer may carry its workdir */
	computer?: string;
	workdir?: string;
	tools?: { tool: string; policy: ToolPolicy }[];
}

export interface CreateConnectionPayload {
	/** explicit id; the daemon slugs the label when absent */
	id?: string;
	kind: 'openrouter' | 'openai_compatible' | 'anthropic' | 'unmapped';
	label: string;
	/** keychain account; defaults to 'default' */
	account?: string;
	/** required for openai_compatible */
	base_url?: string;
	/** travels only in this POST body — stored in the key source, never echoed */
	key?: string;
}

export interface CreateRoutinePayload {
	bot_id: string;
	label: string;
	every_secs: number;
	enabled?: boolean;
}

export interface PatchRoutinePayload {
	enabled?: boolean;
	label?: string;
	every_secs?: number;
}

export interface ChatResponse {
	bot_id?: string;
	message?: { id?: string; content?: string; role?: string };
	[key: string]: unknown;
}

export const api = {
	state: () => request<AppState>('/api/state'),
	patchBot: (id: string, payload: PatchBotPayload) =>
		request<{ bot?: unknown }>(`/api/bots/${encodeURIComponent(id)}`, { method: 'PATCH', body: payload }),
	routines: (botId: string) =>
		request<unknown[]>(`/api/routines?bot=${encodeURIComponent(botId)}`),
	createRoutine: (payload: CreateRoutinePayload) =>
		request<unknown>('/api/routines', { method: 'POST', body: payload }),
	patchRoutine: (id: string, patch: PatchRoutinePayload) =>
		request<unknown>(`/api/routines/${encodeURIComponent(id)}`, { method: 'PATCH', body: patch }),
	createBot: (payload: CreateBotPayload) => request<unknown>('/api/bots', { method: 'POST', body: payload }),
	chat: (botId: string, content: string) =>
		request<ChatResponse>(`/api/bots/${encodeURIComponent(botId)}/chat`, { method: 'POST', body: { content } }),
	answer: (questionId: string, decision: Decision) =>
		request<unknown>(`/api/questions/${encodeURIComponent(questionId)}/answer`, { method: 'POST', body: { decision } }),
	connections: () => request<Connection[]>('/api/connections'),
	createConnection: (payload: CreateConnectionPayload) =>
		request<unknown>('/api/connections', { method: 'POST', body: payload }),
	testConnection: (id: string) =>
		request<ConnectionTestResult>(`/api/connections/${encodeURIComponent(id)}/test`, {
			method: 'POST'
		}),
	runs: () => request<unknown[]>('/api/runs'),
	audit: () => request<unknown[]>('/api/audit'),
	work: (id: string) => request<unknown>(`/api/works/${encodeURIComponent(id)}`),
	runningWorks: () => request<WorkResult[]>('/api/works?status=running'),
	usageToday: () => request<unknown>('/api/usage?period=today')
};
