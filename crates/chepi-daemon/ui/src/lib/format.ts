import type { UsageBucket, UsageTotals } from './types';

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

/** Human cadence hint: 3600 → 'every hour', 90 → 'every 90 s'. */
export function fmtCadence(secs?: number | null): string {
	if (secs == null || !Number.isFinite(secs) || secs <= 0) return 'every ?';
	if (secs % 86400 === 0) {
		const d = secs / 86400;
		return d === 1 ? 'every day' : `every ${d} d`;
	}
	if (secs % 3600 === 0) {
		const h = secs / 3600;
		return h === 1 ? 'every hour' : `every ${h} h`;
	}
	if (secs % 60 === 0) {
		const m = secs / 60;
		return m === 1 ? 'every minute' : `every ${m} m`;
	}
	return `every ${secs} s`;
}

/** Seconds from a cadence field: '3600', '30m', '2h', '1 day' → 86400. */
export function parseCadence(text: string): number | null {
	const t = text.trim().toLowerCase();
	if (!t) return null;
	if (/^\d+$/.test(t)) {
		const n = Number(t);
		return n > 0 ? n : null;
	}
	const m = t.match(/^(\d+)\s*(s|sec|secs|second|seconds|m|min|mins|minute|minutes|h|hr|hour|hours|d|day|days)$/);
	if (!m) return null;
	const n = Number(m[1]);
	const unit = m[2]!;
	const mult = unit.startsWith('s') ? 1 : unit.startsWith('m') ? 60 : unit.startsWith('h') ? 3600 : 86400;
	return n > 0 ? n * mult : null;
}

/** HH:MM:SS clock, for transcript steps and run starts. */
export function fmtClockSec(iso?: string | null): string {
	if (!iso) return '';
	const d = new Date(iso);
	if (Number.isNaN(d.getTime())) return '';
	return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}:${String(
		d.getSeconds()
	).padStart(2, '0')}`;
}

/** Elapsed between two stamps; keeps counting from now while the end is missing. */
export function fmtSpan(startIso?: string | null, endIso?: string | null): string {
	if (!startIso) return '';
	const start = new Date(startIso).getTime();
	if (Number.isNaN(start)) return '';
	const end = endIso ? new Date(endIso).getTime() : Date.now();
	if (Number.isNaN(end)) return '';
	return fmtElapsed(end - start);
}

/** The 'X in · Y out · $Z' usage line from a structured bucket. */
export function fmtUsageLine(usage?: UsageTotals | UsageBucket | null): string {
	if (!usage) return '';
	const parts: string[] = [];
	if (usage.tokens_in != null) parts.push(`${fmtTokens(usage.tokens_in)} in`);
	if (usage.tokens_out != null) parts.push(`${fmtTokens(usage.tokens_out)} out`);
	if (usage.cost != null && usage.cost > 0) parts.push(fmtCost(usage.cost));
	return parts.join(' · ');
}

/** Relative time for a unix-seconds last_run stamp. */
export function fmtRel(unixSecs?: number | null): string {
	if (unixSecs == null || !Number.isFinite(unixSecs) || unixSecs <= 0) return 'never ran';
	const ms = unixSecs * 1000;
	if (!Number.isFinite(ms)) return 'never ran';
	const diff = Date.now() - ms;
	if (diff < 0) return 'just now';
	const mins = Math.floor(diff / 60_000);
	if (mins < 1) return 'just now';
	if (mins < 60) return `${mins} min ago`;
	const hours = Math.floor(mins / 60);
	if (hours < 24) return `${hours} h ago`;
	const days = Math.floor(hours / 24);
	if (days < 30) return `${days} d ago`;
	return new Date(ms).toLocaleDateString();
}
