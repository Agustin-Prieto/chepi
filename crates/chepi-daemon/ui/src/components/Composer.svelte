<script lang="ts">
	import { store } from '../lib/store.svelte';
	import type { Bot } from '../lib/types';

	let { bot }: { bot: Bot } = $props();

	let text = $state('');
	let ta: HTMLTextAreaElement | undefined = $state();

	function autosize(): void {
		if (!ta) return;
		ta.style.height = 'auto';
		ta.style.height = `${ta.scrollHeight}px`;
	}

	async function submit(): Promise<void> {
		const content = text.trim();
		if (!content || store.sending) return;
		text = '';
		autosize();
		await store.send(bot, content);
		ta?.focus();
	}

	function onkeydown(e: KeyboardEvent): void {
		if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
			e.preventDefault();
			void submit();
		}
	}

	function onsubmit(e: Event): void {
		e.preventDefault();
		void submit();
	}
</script>

<form class="composer-wrap" onsubmit={onsubmit}>
	<div class="composer">
		<label class="visually-hidden" for="composer-msg">Message {bot.name}</label>
		<textarea
			id="composer-msg"
			bind:this={ta}
			bind:value={text}
			rows="1"
			placeholder="Message {bot.name}…"
			oninput={autosize}
			onkeydown={onkeydown}
		></textarea>
		<div class="composer-bar">
			<button class="icon-btn" type="button" aria-label="Attach a file" title="Attach a file — not available yet" disabled>
				<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true">
					<path d="M8 3v10M3 8h10" />
				</svg>
			</button>
			<span class="brain"><b>{bot.provider ?? '—'}{bot.model ? ` · ${bot.model}` : ''}</b>{bot.computer ? ` · ${bot.computer}` : ''}</span>
			<button class="send" type="submit" aria-label="Send message" title="Send (↵)" disabled={!text.trim() || store.sending}>
				<svg width="15" height="15" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" aria-hidden="true">
					<path d="M8 13V3M4 7l4-4 4 4" />
				</svg>
			</button>
		</div>
	</div>
</form>
