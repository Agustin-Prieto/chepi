export function fmtCost(v?: number | null): string {
	if (v == null || Number.isNaN(v)) return '$0.00';
	return `$${v.toFixed(2)}`;
}

export function fmtTokens(n?: number | null): string {
	if (n == null) return '—';
	if (n < 1000) return String(n);
	return `${(n / 1000).toFixed(1)}k`;
}

export function fmtClock(iso?: string | null): string {
	if (!iso) return '';
	const d = new Date(iso);
	if (Number.isNaN(d.getTime())) return '';
	return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
}

/** mm:ss (or h:mm:ss) elapsed time. */
export function fmtElapsed(ms: number): string {
	if (!Number.isFinite(ms) || ms < 0) return '';
	const total = Math.floor(ms / 1000);
	const s = total % 60;
	const m = Math.floor(total / 60) % 60;
	const h = Math.floor(total / 3600);
	const mm = String(m).padStart(2, '0');
	const ss = String(s).padStart(2, '0');
	return h > 0 ? `${h}:${mm}:${ss}` : `${m}:${ss}`;
}

/** Elapsed since an ISO timestamp, or '' when unknown. */
export function fmtSince(iso?: string | null): string {
	if (!iso) return '';
	const t = new Date(iso).getTime();
	if (Number.isNaN(t)) return '';
	return fmtElapsed(Date.now() - t);
}
