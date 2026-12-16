<script lang="ts">
	import type { WorkResult } from '../lib/types';

	let { work }: { work: WorkResult } = $props();

	function dead(e: Event): void {
		e.preventDefault();
	}
</script>

<article class="entry">
	<div class="work">
		<div class="work-top">
			<span class="badge">{work.origin ?? 'work'}</span>
			<h3>{work.title ?? work.id}</h3>
		</div>
		{#if work.text}<p>{work.text}</p>{/if}
		<div class="work-foot">
			<a href="#transcript" title="Work transcripts open in step 6" onclick={dead}>View transcript</a>
			{#if work.usage}<span class="usage">{work.usage}</span>{/if}
		</div>
	</div>
</article>
