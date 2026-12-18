<script lang="ts">
	import { store } from '../lib/store.svelte';
	import { auth } from '../lib/auth';

	let value = $state(auth.token);

	async function save(): Promise<void> {
		auth.token = value;
		store.needsToken = false;
		await store.boot();
	}

	function onsubmit(e: Event): void {
		e.preventDefault();
		void save();
	}
</script>

{#if store.needsToken}
	<div class="backdrop">
		<form class="picker auth-card" onsubmit={onsubmit}>
			<h2>Sign in to chepi</h2>
			<p>The daemon answers 401 — paste its bearer token once; it is kept in this browser.</p>
			<label class="visually-hidden" for="auth-token">Token</label>
			<input id="auth-token" type="password" autocomplete="off" placeholder="bearer token" bind:value={value} />
			<button class="btn primary" type="submit" disabled={!value.trim()}>Save and connect</button>
		</form>
	</div>
{/if}
