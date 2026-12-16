<script lang="ts">
	import type { ToolCall } from '../lib/types';

	let { entry }: { entry: ToolCall } = $props();

	let open = $state(false);

	const statusLabel = $derived(entry.status === 'running' ? 'running' : entry.status);
</script>

<article class="entry">
	<div class="tool">
		<button
			class="tool-head"
			type="button"
			aria-expanded={open}
			onclick={() => {
				open = !open;
			}}
		>
			<span class="chev" aria-hidden="true"></span>
			<span class="name">{entry.name}</span>
			{#if entry.arg}<span class="arg">{entry.arg}</span>{/if}
			<span class="status" class:running={entry.status === 'running'} class:err={entry.status === 'error'}>{statusLabel}</span>
			{#if entry.ms != null}<span class="dur">{entry.ms} ms</span>{/if}
		</button>
		{#if open}
			<div class="tool-body" data-open>{entry.result ?? ''}</div>
		{/if}
	</div>
</article>
