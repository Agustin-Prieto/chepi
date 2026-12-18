<script lang="ts">
	import { onMount } from 'svelte';
	import { auth } from './lib/auth';
	import { store } from './lib/store.svelte';
	import Rail from './components/Rail.svelte';
	import ChatScreen from './components/ChatScreen.svelte';
	import CreateBotScreen from './components/CreateBotScreen.svelte';
	import BotSettingsScreen from './components/BotSettingsScreen.svelte';
	import ActivityScreen from './components/ActivityScreen.svelte';
	import TranscriptScreen from './components/TranscriptScreen.svelte';
	import ConnectionsScreen from './components/ConnectionsScreen.svelte';
	import RightSidebar from './components/RightSidebar.svelte';
	import AuthPrompt from './components/AuthPrompt.svelte';

	onMount(() => {
		auth.onUnauthorized(() => {
			store.needsToken = true;
		});

		const mq = window.matchMedia('(max-width: 1120px)');
		const apply = () => {
			store.narrow = mq.matches;
			if (!mq.matches) store.drawerOpen = false;
		};
		apply();
		mq.addEventListener('change', apply);

		void store.boot();

		return () => mq.removeEventListener('change', apply);
	});

	function onKeydown(e: KeyboardEvent): void {
		// Escape closes the drawer (the model picker handles its own Escape).
		if (e.key === 'Escape' && store.narrow && store.drawerOpen) {
			store.drawerOpen = false;
			return;
		}
		// ⌘K / Ctrl+K focuses the rail search (opening the drawer first on narrow screens).
		if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
			e.preventDefault();
			if (store.narrow) store.drawerOpen = true;
			requestAnimationFrame(() => {
				const input = document.getElementById('rail-search') as HTMLInputElement | null;
				input?.focus();
				input?.select();
			});
		}
	}
</script>

<svelte:window onkeydown={onKeydown} />

<button
	class="rail-toggle"
	type="button"
	aria-controls="rail"
	aria-expanded={store.drawerOpen}
	aria-label="Bots sidebar"
	onclick={() => {
		store.drawerOpen = !store.drawerOpen;
	}}
>
	<svg width="18" height="18" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true">
		<path d="M2 4h12M2 8h12M2 12h12" />
	</svg>
</button>
<button
	class="rail-backdrop"
	type="button"
	data-open={store.narrow && store.drawerOpen ? '' : undefined}
	aria-label="Close bots sidebar"
	tabindex="-1"
	onclick={() => {
		store.drawerOpen = false;
	}}
></button>

<div class="app">
	<Rail open={store.narrow && store.drawerOpen} inert={store.narrow && !store.drawerOpen} />
	{#if store.screen === 'chat'}
		<ChatScreen />
	{:else if store.screen === 'create-bot'}
		<CreateBotScreen initialCatervaId={store.createCatervaId} />
	{:else if store.screen === 'bot-settings' && store.activeBot}
		<BotSettingsScreen bot={store.activeBot} />
	{:else if store.screen === 'activity'}
		<ActivityScreen />
	{:else if store.screen === 'transcript'}
		<TranscriptScreen />
	{:else if store.screen === 'connections'}
		<ConnectionsScreen />
	{:else}
		<ChatScreen />
	{/if}
	<!-- The new screens carry their own contextual sidebars (By bot/Periods,
	     Run/Usage, Auth/Keychain); the bot sidebar stays on the chat screens. -->
	{#if !store.narrow && (store.screen === 'chat' || store.screen === 'create-bot' || store.screen === 'bot-settings')}
		<RightSidebar />
	{/if}
</div>

<AuthPrompt />
