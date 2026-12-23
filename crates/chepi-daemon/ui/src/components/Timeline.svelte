<script lang="ts">
	import { fmtClock } from '../lib/format';
	import { store } from '../lib/store.svelte';
	import type { Bot, Entry } from '../lib/types';
	import QuestionCard from './QuestionCard.svelte';
	import ToolCard from './ToolCard.svelte';
	import WorkCard from './WorkCard.svelte';

	let { bot }: { bot: Bot } = $props();

	const entries: Entry[] = $derived(store.entries(bot.id));

	let scroller: HTMLElement | undefined = $state();

	// Keep the newest entry in view while the timeline grows.
	$effect(() => {
		void entries.length;
		const last = entries[entries.length - 1];
		if (last && scroller) scroller.scrollTop = scroller.scrollHeight;
	});

	function paragraphs(content: string): string[] {
		return content.split(/\n{2,}/).filter((p) => p.length > 0);
	}
</script>

<section class="timeline" bind:this={scroller} aria-label="Timeline">
	<div class="thread">
		<div class="thread-id">
			<span class="tn">{bot.name}</span>
			<span class="sep" aria-hidden="true">·</span>
			<span>{bot.provider ?? 'no provider'}{bot.model ? ` · ${bot.model}` : ''}</span>
			<span class="sep" aria-hidden="true">·</span>
			<span>{bot.computer ?? 'no computer'}{bot.workdir ? ` ${bot.workdir}` : ''}</span>
			<span class="sep" aria-hidden="true">·</span>
			<button
				class="gear"
				type="button"
				aria-label="Bot settings"
				title="Bot settings"
				onclick={() => store.openBotSettings(bot.id)}
			>
				<svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" aria-hidden="true">
					<circle cx="8" cy="8" r="2.4" />
					<path d="M8 1.4v2.2M8 12.4v2.2M1.4 8h2.2M12.4 8h2.2M3.4 3.4l1.6 1.6M11 11l1.6 1.6M12.6 3.4 11 5M5 11l-1.6 1.6" />
				</svg>
			</button>
		</div>

		{#each entries as entry (entry.key)}
			{#if entry.kind === 'message'}
				<article class="entry">
					<div class="who">
						<strong>{entry.role === 'user' ? 'You' : bot.name}</strong>
						{#if entry.at}<span class="time">{fmtClock(entry.at)}</span>{/if}
					</div>
					{#if entry.role === 'user'}
						<div class="you-msg">{entry.content}</div>
					{:else}
						<div class="bot-msg">
							{#each paragraphs(entry.content) as p, i (i)}
								<p>{p}{#if entry.streaming && i === paragraphs(entry.content).length - 1}<span class="caret" aria-hidden="true"></span>{/if}</p>
							{/each}
							{#if entry.streaming && paragraphs(entry.content).length === 0}
								<p><span class="caret" aria-hidden="true"></span></p>
							{/if}
						</div>
					{/if}
				</article>
			{:else if entry.kind === 'tool'}
				<ToolCard entry={entry} />
			{:else if entry.kind === 'question'}
				<QuestionCard question={entry.question} botName={bot.name} trusted={entry.trusted} />
			{:else if entry.kind === 'error'}
				<div class="error-entry" role="alert">{entry.text}</div>
			{:else}
				<WorkCard work={entry.work} />
			{/if}
		{/each}
	</div>
</section>
