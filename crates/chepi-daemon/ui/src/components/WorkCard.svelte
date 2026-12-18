<script lang="ts">
	import { fmtClock, fmtUsageLine } from '../lib/format';
	import { store } from '../lib/store.svelte';
	import type { WorkResult } from '../lib/types';

	let { work }: { work: WorkResult } = $props();

	// A routine result carries its own badge: «Routine · 08:00» (design §5).
	// A bot-to-bot result (S5) shows the sender's name from the store when it
	// resolves: «Bot · Reviewer»; plain «Bot» otherwise, never the raw origin.
	const senderName = $derived(
		work.from ? store.data.bots.find((b) => b.id === work.from)?.name : undefined
	);
	const badge = $derived(
		work.origin === 'bot'
			? senderName
				? `Bot · ${senderName}`
				: 'Bot'
			: work.origin === 'routine' && fmtClock(work.at)
				? `Routine · ${fmtClock(work.at)}`
				: (work.origin ?? 'work')
	);

	// The usage line: pre-formatted when the event carried one, built from
	// the structured totals (work.finished, step 6) otherwise.
	const usageLine = $derived(work.usage ?? fmtUsageLine(work.usage_totals));

	function openTranscript(e: Event): void {
		e.preventDefault();
		store.openTranscript(work.id);
	}
</script>

<article class="entry">
	<div class="work">
		<div class="work-top">
			<span class="badge">{badge}</span>
			<h3>{work.title ?? work.id}</h3>
		</div>
		{#if work.text}<p>{work.text}</p>{/if}
		<div class="work-foot">
			<a href="#transcript" title="Open the run transcript" onclick={openTranscript}>View transcript</a>
			{#if usageLine}<span class="usage">{usageLine}</span>{/if}
		</div>
	</div>
</article>
