// Bearer-token auth module (S2: single bearer token).
//
// The token is kept in localStorage and attached as
// `Authorization: Bearer <token>` to every API call and to the SSE
// stream (which is fetch-based, so headers work; see sse.ts).
// A token passed as `?token=` in the URL is adopted once on boot and
// stripped from the address bar — handy for tailnet bookmarks.

const KEY = 'chepi.token';

function readStored(): string {
	try {
		return localStorage.getItem(KEY) ?? '';
	} catch {
		return '';
	}
}

let current = readStored();

// Adopt ?token= once, then clean the URL.
if (!current && typeof location !== 'undefined') {
	const fromUrl = new URLSearchParams(location.search).get('token');
	if (fromUrl) {
		current = fromUrl;
		try {
			localStorage.setItem(KEY, fromUrl);
		} catch {
			/* private mode: keep in-memory only */
		}
		history.replaceState(null, '', location.pathname + location.hash);
	}
}

let unauthorizedHandler: (() => void) | null = null;

export const auth = {
	get token(): string {
		return current;
	},
	set token(value: string) {
		current = value.trim();
		try {
			if (current) localStorage.setItem(KEY, current);
			else localStorage.removeItem(KEY);
		} catch {
			/* private mode: keep in-memory only */
		}
	},
	clear(): void {
		auth.token = '';
	},
	headers(): Record<string, string> {
		return current ? { Authorization: `Bearer ${current}` } : {};
	},
	/** Register the callback fired on any 401 (prompts for a token). */
	onUnauthorized(fn: () => void): void {
		unauthorizedHandler = fn;
	},
	fireUnauthorized(): void {
		unauthorizedHandler?.();
	}
};
