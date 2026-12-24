<script lang="ts">
	let size = $state(1_000_000);
	const steps = $derived(Math.floor(Math.log2(size)) + 1);
</script>

<label class="block">
	A list of <b>{size.toLocaleString('en')}</b> takes at most <b>{steps}</b> steps
	<input
		class="mt-2 block w-full accent-cyan-600"
		type="range"
		min="1"
		max="1000000"
		bind:value={size}
	/>
</label>

<div class="mt-3 flex h-6 gap-1" aria-hidden="true">
	{#each { length: steps } as _, i (i)}
		<i class="rounded-sm bg-cyan-600" style:flex={2 ** -i} style:min-width="2px"></i>
	{/each}
</div>
