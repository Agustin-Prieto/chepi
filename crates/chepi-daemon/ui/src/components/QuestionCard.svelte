<script lang="ts">
	import { store } from '../lib/store.svelte';
	import type { Question } from '../lib/types';

	let { question, botName }: { question: Question; botName: string } = $props();

	let pending = $state(false);

	async function answer(decision: 'allow_once' | 'always' | 'deny'): Promise<void> {
		if (pending) return;
		pending = true;
		await store.answerQuestion(question, decision);
		pending = false;
	}
</script>

<article class="entry">
	<div class="ask" role="group" aria-label="Permission question">
		<p class="ask-label">Permission required{question.kind ? ` · ${question.kind}` : ''}</p>
		<h3>{question.title}</h3>
		{#if question.context}
			<p class="ctx">{question.context}</p>
		{:else}
			<p class="ctx">The loop is paused until you decide.</p>
		{/if}
		{#if question.command}<div class="cmd">{question.command}</div>{/if}
		<div class="ask-actions">
			<button class="btn primary" type="button" disabled={pending} onclick={() => void answer('allow_once')}>Allow once</button>
			<button class="btn" type="button" disabled={pending} onclick={() => void answer('always')}>Always allow for {botName}</button>
			<button class="btn ghost" type="button" disabled={pending} onclick={() => void answer('deny')}>Deny</button>
		</div>
	</div>
</article>
