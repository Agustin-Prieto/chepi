// The tool catalog the runtime registers (engine.rs's match), single
// source for every surface that lists tools. Keep in sync with
// `chepi-runtime/src/engine.rs`'s registry: a binding for a name not in
// this list silently registers nothing.

export interface ToolCatalogEntry {
	tool: string;
	desc: string;
}

export const TOOL_CATALOG: ToolCatalogEntry[] = [
	{ tool: 'fs_read', desc: 'Read a file from the computer' },
	{ tool: 'fs_write', desc: 'Write a file on the computer' },
	{ tool: 'fs_list', desc: 'List a directory on the computer' },
	{ tool: 'exec', desc: 'Run a command on the computer' },
	{ tool: 'send_to_bot', desc: "Message another bot in this bot's caterva" }
];
