<script lang="ts">
	import './widget.css';
	import Bar from './lib/Bar.svelte';
	import { store, bump } from './lib/state.svelte.ts';
	import dot from './lib/dot.png';
	import source from './lib/state.svelte.ts?raw';

	let { start = '1' }: { start?: string } = $props();
	let extra = $state(Number(start));
</script>

<div class="rounded-lg bg-brand p-4 text-white" data-testid="widget">
	<button class="px-[calc(1rem+2px)] underline" onclick={() => (extra++, bump())}>add</button>
	<output>{store.count + extra}</output>
	{#each [1, 2, 3] as n (n)}<Bar height={n * 10} />{/each}
	<img src={dot} alt="" /><code>{source.split('\n').length}</code>
</div>

<style>
	output {
		font-weight: 900;
	}
	button:hover {
		opacity: 0.5;
	}
</style>
