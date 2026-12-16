<script lang="ts">
	import { store } from '../lib/store.svelte';
	import Timeline from './Timeline.svelte';
	import Composer from './Composer.svelte';

	const bot = $derived(store.activeBot);
</script>

<main class="main">
	{#if bot}
		<Timeline bot={bot} />
		<Composer bot={bot} />
	{:else}
		<div class="empty">
			<p>{store.loaded ? 'No bots yet — create one with the + next to a caterva.' : 'Connecting to the daemon…'}</p>
		</div>
	{/if}
</main>
