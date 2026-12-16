import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// The daemon (T2) serves `dist/` at `/`; the dev server proxies /api to it.
// Adjust the port if the daemon listens elsewhere.
export default defineConfig({
	plugins: [svelte()],
	server: {
		proxy: {
			'/api': {
				target: 'http://127.0.0.1:8787',
				ws: true
			}
		}
	},
	build: {
		target: 'es2022'
	}
});
