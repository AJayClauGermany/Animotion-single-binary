<script>
	import { Action, Code, Presentation, Slide, Transition } from '@animotion/core';
	import { tween } from '@animotion/motion';

	let code;
	const circle = tween({ x: 0, fill: '#00ffff' });
</script>

<Presentation>
	<Slide class="h-full place-content-center place-items-center">
		<p class="text-6xl font-bold">🪄 Hello</p>
		<Transition class="mt-8 text-3xl text-zinc-400">Press → to go on</Transition>
	</Slide>

	<Slide class="h-full place-content-center place-items-center">
		<svg width="560" height="160" viewBox="-80 -80 560 160">
			<circle cx={circle.x} cy="0" r="80" fill={circle.fill} />
		</svg>

		<div class="mt-12">
			<Code bind:this={code} lang="js" theme="poimandres" code="circle.to({'{'} x: 0 {'}'});" />
		</div>

		<Action
			do={async () => {
				await code.update`circle.to({ x: 400, fill: '#ffff00' });`;
				await circle.to({ x: 400, fill: '#ffff00' });
			}}
			undo={async () => {
				await code.update`circle.to({ x: 0 });`;
				await circle.to({ x: 0, fill: '#00ffff' });
			}}
		/>
	</Slide>
</Presentation>
