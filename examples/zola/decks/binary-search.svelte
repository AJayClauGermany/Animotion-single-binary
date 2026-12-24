<script lang="ts">
	import { Action, Code, Presentation, Slide, Transition } from '@animotion/core';
	import Cells from './parts/Cells.svelte';

	type Step = { low: number; high: number; middle?: number; found?: boolean };

	const values = [2, 5, 8, 12, 16, 23, 38, 56];
	const start: Step = { low: 0, high: 7 };

	let step = $state(start);
	let code: ReturnType<typeof Code>;

	const steps: { lines: string; to: Step }[] = [
		{ lines: '3-4', to: { low: 0, high: 7, middle: 4 } },
		{ lines: '6', to: { low: 5, high: 7 } },
		{ lines: '3-4', to: { low: 5, high: 7, middle: 6 } },
		{ lines: '7', to: { low: 5, high: 5 } },
		{ lines: '3-5', to: { low: 5, high: 5, middle: 5, found: true } }
	];

	function show(index: number) {
		step = steps[index]?.to ?? start;
		return code.selectLines`${steps[index]?.lines ?? '*'}`;
	}
</script>

<Presentation>
	<Slide class="h-full place-content-center place-items-center">
		<h1 class="text-6xl font-bold">Binary search</h1>
		<Transition class="mt-6 text-3xl text-zinc-400">Where is 23?</Transition>
	</Slide>

	<Slide class="h-full place-content-center place-items-center gap-12">
		<Cells {values} {...step} />

		<Code
			bind:this={code}
			lang="rust"
			theme="poimandres"
			options={{ containerStyle: false }}
			code={`
				let (mut low, mut high) = (0, values.len());
				while low < high {
				    let middle = (low + high) / 2;
				    match values[middle].cmp(&target) {
				        Equal => return Some(middle),
				        Less => low = middle + 1,
				        Greater => high = middle,
				    }
				}
			`}
		/>

		{#each steps as _, i}
			<Action do={() => show(i)} undo={() => show(i - 1)} />
		{/each}
	</Slide>
</Presentation>
