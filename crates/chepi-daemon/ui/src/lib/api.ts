import { auth } from './auth';
import type { AppState, Connection, Decision, WorkResult } from './types';

export class ApiError extends Error {
	constructor(
		readonly status: number,
		message: string
	) {
		super(message);
		this.name = 'ApiError';
	}
}

async function request<T>(path: string, init?: { method?: string; body?: unknown }): Promise<T> {
	const method = init?.method ?? 'GET';
	const res = await fetch(path, {
		method,
		headers: {
			...auth.headers(),
			...(init?.body !== undefined ? { 'content-type': 'application/json' } : {})
		},
		body: init?.body !== undefined ? JSON.stringify(init.body) : undefined
	});
	if (res.status === 401) {
		auth.fireUnauthorized();
		throw new ApiError(401, 'unauthorized');
	}
	if (!res.ok) throw new ApiError(res.status, `${method} ${path} → ${res.status}`);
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

export interface ChatResponse {
	bot_id?: string;
	message?: { id?: string; content?: string; role?: string };
	[key: string]: unknown;
}

export const api = {
	state: () => request<AppState>('/api/state'),
	createBot: (payload: CreateBotPayload) => request<unknown>('/api/bots', { method: 'POST', body: payload }),
	chat: (botId: string, content: string) =>
		request<ChatResponse>(`/api/bots/${encodeURIComponent(botId)}/chat`, { method: 'POST', body: { content } }),
	answer: (questionId: string, decision: Decision) =>
		request<unknown>(`/api/questions/${encodeURIComponent(questionId)}/answer`, { method: 'POST', body: { decision } }),
	connections: () => request<Connection[]>('/api/connections'),
	runningWorks: () => request<WorkResult[]>('/api/works?status=running'),
	usageToday: () => request<unknown>('/api/usage?period=today')
};
