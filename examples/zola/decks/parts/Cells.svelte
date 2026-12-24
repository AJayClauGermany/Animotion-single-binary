<script lang="ts">
	type Props = { values: number[]; low: number; high: number; middle?: number; found?: boolean };

	let { values, low, high, middle, found = false }: Props = $props();
</script>

<div class="flex gap-3">
	{#each values as value, i (value)}
		<div
			class={[
				'grid size-20 place-content-center rounded-xl text-3xl font-bold transition-all duration-500',
				i === middle && found && 'scale-115 bg-lime-400 text-black',
				i === middle && !found && 'scale-115 bg-cyan-300 text-black',
				i !== middle && 'bg-zinc-700',
				(i < low || i > high) && 'opacity-20'
			]}
		>
			{value}
		</div>
	{/each}
</div>
