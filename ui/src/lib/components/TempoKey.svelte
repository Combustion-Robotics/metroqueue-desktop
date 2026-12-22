<!-- A song's BPM and key, e.g. "124 · 8A". Empty until they are known, and a song that stays on
     screen for a second without them is analysed: scrolling past a long list shouldn't fetch it. -->
<script lang="ts">
	import type { SongItem } from '$lib/api';
	import { analyseTempoKey, lookUpTempoKey, tempoKeyOf } from '$lib/tempokey.svelte';

	let { song }: { song: SongItem } = $props();
	const label = $derived(tempoKeyOf(song.video_id));

	$effect(() => lookUpTempoKey(song));

	function whileSeen(node: HTMLElement) {
		const wanted = song;
		let timer: ReturnType<typeof setTimeout>;
		const io = new IntersectionObserver(([e]) => {
			clearTimeout(timer);
			if (e.isIntersecting) timer = setTimeout(() => analyseTempoKey(wanted), 1000);
		});
		io.observe(node);
		return () => {
			clearTimeout(timer);
			io.disconnect();
		};
	}
</script>

{#if label === undefined}
	<span class="-mr-[5px] h-3 w-px shrink-0" {@attach whileSeen}></span>
{:else if label}
	<span class="mr-0.5 shrink-0 rounded-sm bg-surface-container-highest px-1 text-[10px] tabular-nums">
		{label}
	</span>
{/if}
