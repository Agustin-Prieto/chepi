import { auth } from './auth';
import type { SSEEvent } from './types';

// SSE client (S3) — fetch-based on purpose: EventSource cannot set the
// `Authorization` header, and the daemon expects the single bearer token
// on every call. We stream `text/event-stream` manually and reconnect
// with backoff; the store re-reads GET /api/state after every reconnect.

export type SseStatus = 'connecting' | 'open' | 'reconnecting';

function parseBlock(block: string): SSEEvent | null {
	let eventName = '';
	const data: string[] = [];
	for (const rawLine of block.split('\n')) {
		const line = rawLine.endsWith('\r') ? rawLine.slice(0, -1) : rawLine;
		if (!line || line.startsWith(':')) continue;
		const colon = line.indexOf(':');
		const field = colon === -1 ? line : line.slice(0, colon);
		let value = colon === -1 ? '' : line.slice(colon + 1);
		if (value.startsWith(' ')) value = value.slice(1);
		if (field === 'event') eventName = value;
		else if (field === 'data') data.push(value);
	}
	if (!data.length) return null;
	const text = data.join('\n');
	try {
		const parsed: unknown = JSON.parse(text);
		if (parsed && typeof parsed === 'object' && 'type' in parsed) {
			const type = (parsed as { type: unknown }).type;
			if (typeof type === 'string') return { ...(parsed as Record<string, unknown>), type };
		}
		if (eventName) return { type: eventName, data: parsed };
	} catch {
		// Non-JSON payloads: surface them as a generic event.
		if (eventName) return { type: eventName, data: text };
	}
	return null;
}

export interface SseHandle {
	stop(): void;
}

export function connectSSE(url: string, onEvent: (ev: SSEEvent) => void, onStatus: (s: SseStatus) => void): SseHandle {
	const ctrl = new AbortController();
	let stopped = false;

	void (async () => {
		let delay = 1000;
		while (!stopped) {
			try {
				onStatus('connecting');
				const res = await fetch(url, {
					headers: { ...auth.headers(), Accept: 'text/event-stream' },
					signal: ctrl.signal
				});
				if (res.status === 401) {
					auth.fireUnauthorized();
					// Wait for the token prompt; keep the loop alive but
					// back off like any other reconnect (no fixed 1 s
					// loop hammering while unauthenticated).
					await sleep(delay);
					delay = Math.min(delay * 2, 15_000);
					continue;
				}
				if (!res.ok || !res.body) throw new Error(`SSE ${res.status}`);
				onStatus('open');
				delay = 1000;

				const reader = res.body.getReader();
				const decoder = new TextDecoder();
				let buffer = '';
				for (;;) {
					const { done, value } = await reader.read();
					if (done) break;
					// CRLF-tolerant: frames may be separated by \r\n\r\n
					// (e.g. proxies rewriting line endings); normalize so
					// the \n\n split never misses them.
					buffer += decoder.decode(value, { stream: true }).replace(/\r\n/g, '\n');
					let sep = buffer.indexOf('\n\n');
					while (sep !== -1) {
						const ev = parseBlock(buffer.slice(0, sep));
						buffer = buffer.slice(sep + 2);
						sep = buffer.indexOf('\n\n');
						if (ev && !stopped) onEvent(ev);
					}
				}
			} catch {
				if (ctrl.signal.aborted) return;
			}
			if (stopped) return;
			// The stream dropped: reconnect, and the store re-reads /api/state.
			onStatus('reconnecting');
			await sleep(delay);
			delay = Math.min(delay * 2, 15_000);
		}
	})();

	return {
		stop() {
			stopped = true;
			ctrl.abort();
		}
	};
}

function sleep(ms: number): Promise<void> {
	return new Promise((r) => setTimeout(r, ms));
}
