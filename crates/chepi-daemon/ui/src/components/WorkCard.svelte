<script lang="ts">
	import { fmtClock } from '../lib/format';
	import type { WorkResult } from '../lib/types';

	let { work }: { work: WorkResult } = $props();

	// A routine result carries its own badge: «Routine · 08:00» (design §5).
	const badge = $derived(
		work.origin === 'routine' && fmtClock(work.at)
			? `Routine · ${fmtClock(work.at)}`
			: (work.origin ?? 'work')
	);

	function dead(e: Event): void {
		e.preventDefault();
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
			<a href="#transcript" title="Work transcripts open in step 6" onclick={dead}>View transcript</a>
			{#if work.usage}<span class="usage">{work.usage}</span>{/if}
		</div>
	</div>
</article>
