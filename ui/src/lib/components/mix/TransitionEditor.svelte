<script lang="ts">
	// The user's own transition between two songs: where it is, how long and in which style. A port of
	// MetroQueue's editor. What the user hasn't set follows what Smart mix finds in the songs.
	import { onMount, untrack } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { MinusSignIcon, PlusSignIcon } from '@hugeicons/core-free-icons';
	import * as AlertDialog from '$lib/components/ui/alert-dialog';
	import * as Dialog from '$lib/components/ui/dialog';
	import { Button } from '$lib/components/ui/button';
	import { Chip } from '$lib/components/ui/chip';
	import * as Tabs from '$lib/components/ui/tabs';
	import { Switch } from '$lib/components/ui/switch';
	import * as api from '$lib/api';
	import type { CustomTransition, MixAnalysis, SongItem, TransitionStyle } from '$lib/api';
	import { t, type TranslationKey } from '$lib/i18n.svelte';
	import { playback, toast, ui } from '$lib/player.svelte';
	import { formatClock } from '$lib/timecode';
	import {
		clampDuration,
		clampEnd,
		clampStart,
		confidentTempo,
		formatPosition,
		incomingToAxis,
		keyLabel,
		type Edit,
		type Timeline
	} from '$lib/timeline';
	import {
		applyPreset,
		curvesOf,
		KINDS,
		PRESETS,
		presetOf,
		TABS,
		type CurveKind,
		type CurveTab,
		type TransitionCurves
	} from '$lib/curves';
	import TransitionTimeline from './TransitionTimeline.svelte';

	let { from, to }: { from: SongItem; to: SongItem } = $props();

	const STYLES: TransitionStyle[] = ['FADE', 'FILTER', 'ECHO', 'RISE', 'CUT'];
	const styleName = (s: string) => t(`settings.mix.style_${s.toLowerCase()}` as TranslationKey);
	const STEP_MS = 100;

	let info = $state.raw<api.TransitionInfo | null>(null);
	/** Null is automatic. */
	let edits = $state({
		style: null as TransitionStyle | null,
		durationMs: null as number | null,
		endMs: null as number | null,
		startMs: null as number | null,
		tempoMatch: true,
		curves: null as TransitionCurves | null
	});
	let curveTab = $state<CurveTab>('volume');
	/** The EQ band on the timeline. */
	let band = $state<CurveKind>('low');
	let customizing = $state(false);
	let snap = $state(true);
	let analysing = $state({ tail: true, head: true });
	let confirmDiscard = $state(false);
	let busy = $state(false);

	const editsOf = (saved: CustomTransition | null) => ({
		style: saved?.style ?? null,
		durationMs: saved?.durationMs ?? null,
		endMs: saved?.outgoingEndMs ?? null,
		startMs: saved?.incomingStartMs ?? null,
		tempoMatch: saved?.tempoMatch ?? true,
		curves: saved?.curves ?? null
	});
	const dirty = $derived(
		!!info && JSON.stringify(edits) !== JSON.stringify(editsOf(info.saved))
	);
	const style = $derived(edits.style ?? info?.auto.style ?? 'FADE');
	const cut = $derived(style === 'CUT');
	const curves = $derived(edits.curves ?? curvesOf(style));
	const curveKind = $derived(curveTab === 'eq' ? band : KINDS[curveTab][0]);
	const preset = $derived(presetOf(curveTab, curves));
	const durationMs = $derived(edits.durationMs ?? info?.auto.durationMs ?? 0);

	const model = $derived.by((): Timeline | null => {
		if (!info?.fromMs) return null;
		return {
			fromMs: info.fromMs,
			toMs: info.toMs,
			endMs: Math.min(edits.endMs ?? info.auto.endMs, info.fromMs),
			durationMs: cut ? 0 : durationMs,
			startMs: edits.startMs ?? info.auto.startMs,
			cut,
			tail: info.tail,
			head: info.head,
			autoEndMs: info.auto.endMs,
			autoStartMs: info.auto.startMs
		};
	});

	const edited = (): CustomTransition => ({
		fromId: from.video_id,
		toId: to.video_id,
		style,
		durationMs,
		outgoingEndMs: edits.endMs,
		incomingStartMs: edits.startMs,
		tempoMatch: edits.tempoMatch,
		curves: $state.snapshot(edits.curves)
	});

	// --- loading --------------------------------------------------------------------------------------
	let asked = 0;
	/** What plays with the edits as they are. Only the latest answer counts. */
	async function refresh() {
		const n = ++asked;
		try {
			const next = await api.getTransition(from, to, dirty ? edited() : null);
			if (n === asked) info = next;
		} catch (e) {
			toast.error(String(e));
		}
	}
	async function analyse(song: SongItem, end: 'tail' | 'head') {
		await api.analyseSongEnd(song, end === 'tail').catch(() => false);
		await refresh();
		analysing[end] = false;
	}
	onMount(async () => {
		await refresh();
		edits = editsOf(info?.saved ?? null);
		analyse(from, 'tail');
		analyse(to, 'head');
	});
	$effect(() => {
		void JSON.stringify(edits);
		untrack(() => info && refresh());
	});

	// --- actions --------------------------------------------------------------------------------------
	const close = () => (ui.transition = null);
	const askClose = () => (dirty ? (confirmDiscard = true) : close());

	async function run(action: () => Promise<unknown>) {
		busy = true;
		try {
			await action();
		} catch (e) {
			toast.error(String(e));
		} finally {
			busy = false;
		}
	}
	/** Takes over what is stored now, after a save or a delete. */
	async function reload() {
		asked++; // an answer still on its way is from before
		info = await api.getTransition(from, to, null);
		edits = editsOf(info.saved);
	}
	const save = () =>
		run(async () => {
			await api.saveTransition(edited());
			close();
		});
	const remove = () =>
		run(async () => {
			await api.deleteTransition(from.video_id, to.video_id);
			await reload();
		});
	const preview = () =>
		run(async () => {
			const played = await api.previewTransition(from, to, edited());
			await reload();
			if (!played) toast.error(t('transition.preview_failed'));
		});
	const turnOn = () =>
		run(async () => {
			await api.setSetting('mix_mode', 'CROSSFADE');
			await api.setSetting('crossfade', 'true');
			await refresh();
		});

	function edit(e: Edit) {
		Object.assign(edits, e);
	}
	/** A style brings its own shapes. */
	function pickStyle(s: TransitionStyle | null) {
		edits.style = s;
		edits.curves = null;
	}
	/** Curves belong to a style, so one still on automatic is settled. */
	function changeCurves(c: TransitionCurves) {
		edits.style = style;
		edits.curves = c;
	}

	// --- playhead -------------------------------------------------------------------------------------
	// Position ticks come at ~4 Hz; in between it moves with the clock.
	let now = $state(performance.now());
	$effect(() => {
		if (playback.paused) return;
		let frame = requestAnimationFrame(function tick() {
			now = performance.now();
			frame = requestAnimationFrame(tick);
		});
		return () => cancelAnimationFrame(frame);
	});
	const playheadMs = $derived.by(() => {
		const id = playback.now?.videoId;
		if (!model || (id !== from.video_id && id !== to.video_id)) return null;
		const ahead = playback.paused ? 0 : Math.max(0, now - playback.positionAt) * playback.speed;
		const ms = playback.position * 1000 + ahead;
		return id === from.video_id ? ms : incomingToAxis(model, ms);
	});

	// --- wording --------------------------------------------------------------------------------------
	const seconds = (ms: number) => t('transition.seconds', { secs: (ms / 1000).toFixed(1) });
	const clock = (ms: number) => formatClock(Math.round(ms / 1000));
	function tempoText(a: MixAnalysis | null, loading: boolean) {
		if (!a) return t(loading ? 'transition.analysing' : 'transition.bpm_unknown');
		const bpm = confidentTempo(a)
			? t('transition.bpm', { bpm: Math.round(a.bpm) })
			: t('transition.bpm_unknown');
		const key = keyLabel(a.musicalKey);
		return key ? `${bpm} · ${t('transition.key', key)}` : bpm;
	}
	const laneStatus = (a: MixAnalysis | null, loading: boolean) =>
		a?.waveform ? null : t(loading ? 'transition.analysing' : 'transition.no_waveform');

	/** "Smart mix · Filter, tempos match" */
	const summary = $derived.by(() => {
		if (!info) return '';
		const { source, plan, reason } = info.planned;
		const name =
			source === 'SMART' || source === 'CROSSFADE'
				? t(`settings.mix.mode_${source.toLowerCase()}` as TranslationKey)
				: t(`transition.source_${source.toLowerCase()}` as TranslationKey);
		if (!plan) return name;
		const why =
			reason?.style && reason.style !== 'DEFAULT'
				? `, ${t(`transition.reason_${reason.style.toLowerCase()}` as TranslationKey)}`
				: '';
		return `${name} · ${styleName(plan.style)}${why}`;
	});
	/** What else is worth knowing about it; unknowns are left out. */
	const details = $derived.by(() => {
		const plan = info?.planned.plan;
		if (!info || !plan) return [];
		const { tail, head, fromMs } = info;
		const { source, reason } = info.planned;
		const out: string[] = [];
		const tempo = reason?.tempo ?? (plan.incomingSpeed !== 1 ? 'MATCHED' : null);
		if (tempo === 'MATCHED') {
			const percent = (plan.incomingSpeed - 1) * 100;
			out.push(
				t('transition.tempo_matched', { percent: (percent > 0 ? '+' : '') + percent.toFixed(1) })
			);
		} else if (tempo === 'ALIGNED') out.push(t('transition.tempo_aligned'));
		else if (tempo === 'TOO_FAR' && tail && head)
			out.push(
				t('transition.tempo_too_far', { from: Math.round(tail.bpm), to: Math.round(head.bpm) })
			);
		const keys = [keyLabel(tail?.musicalKey), keyLabel(head?.musicalKey)];
		if (reason?.harmony && keys[0] && keys[1])
			out.push(
				t(`transition.keys_${reason.harmony.toLowerCase()}` as TranslationKey, {
					from: keys[0].code,
					to: keys[1].code
				})
			);
		const start = clock(plan.startPositionMs);
		out.push(
			plan.style === 'CUT'
				? t('transition.plan_switches', { time: start })
				: t('transition.plan_starts', { time: start, secs: Math.round(plan.durationMs / 1000) })
		);
		if ((plan.incomingStartMs ?? 0) >= 1000)
			out.push(t('transition.plan_next_start', { time: clock(plan.incomingStartMs!) }));
		const skipped = (tail?.endOfAudioMs ?? fromMs) - plan.startPositionMs - plan.durationMs;
		if (skipped >= 1000)
			out.push(t('transition.plan_outro_skip', { secs: Math.round(skipped / 1000) }));
		if (source === 'SMART' && !reason) out.push(t('transition.not_analysed'));
		else if (reason && !reason.withIncoming) out.push(t('transition.without_next'));
		return out;
	});
</script>

{#snippet lane(song: SongItem, tempo: string, color: string)}
	<div class="flex items-center gap-3">
		<span class="h-9 w-1 shrink-0 rounded-full {color}"></span>
		{#if song.thumbnail}
			<img src={song.thumbnail} alt="" class="size-10 shrink-0 rounded-md object-cover" />
		{/if}
		<div class="min-w-0 flex-1">
			<p class="truncate text-sm font-medium">{song.title}</p>
			<p class="truncate text-xs text-muted-foreground">{song.artists}</p>
		</div>
		<span class="shrink-0 text-xs text-muted-foreground tabular-nums">{tempo}</span>
	</div>
{/snippet}

<!-- A value with buttons to nudge it, and one to hand it back to automatic. -->
{#snippet value(name: string, text: string, nudge: (ms: number) => void, reset?: () => void)}
	<div class="min-w-0 flex-1">
		<div class="flex h-6 items-center gap-1.5 text-xs text-muted-foreground">
			<span class="truncate">{name}</span>
			{#if reset}
				<button
					type="button"
					class="cursor-pointer rounded px-1 text-primary outline-none hover:text-primary/80 focus-visible:ring-2 focus-visible:ring-ring"
					onclick={reset}
				>
					{t('transition.auto')}
				</button>
			{:else}
				<span>· {t('transition.auto')}</span>
			{/if}
		</div>
		<div class="flex items-center gap-1">
			<Button
				variant="ghost"
				size="icon-sm"
				aria-label={t('transition.earlier', { name })}
				onclick={() => nudge(-STEP_MS)}
			>
				<HugeiconsIcon icon={MinusSignIcon} class="size-4" />
			</Button>
			<span class="min-w-16 text-center text-sm font-semibold tabular-nums">{text}</span>
			<Button
				variant="ghost"
				size="icon-sm"
				aria-label={t('transition.later', { name })}
				onclick={() => nudge(STEP_MS)}
			>
				<HugeiconsIcon icon={PlusSignIcon} class="size-4" />
			</Button>
		</div>
	</div>
{/snippet}

<Dialog.Root bind:open={() => true, (open) => !open && askClose()}>
	<Dialog.Content class="flex max-h-[92dvh] flex-col gap-0 overflow-hidden p-0 sm:max-w-4xl">
		<div class="px-6 pt-6 pr-14 pb-4">
			<Dialog.Title class="font-heading text-base font-semibold">{t('transition.title')}</Dialog.Title>
			<Dialog.Description class="truncate text-xs text-muted-foreground">
				{t('transition.songs', { from: from.title, to: to.title })}
			</Dialog.Description>
		</div>

		{#if info}
			<div class="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-6 pb-4">
				{#if info.planned.source === 'OFF'}
					<div
						class="flex items-center justify-between gap-4 rounded-lg bg-secondary-container px-4 py-3 text-sm text-on-secondary-container"
					>
						{t('transition.off_note')}
						<Button size="sm" class="shrink-0" disabled={busy} onclick={turnOn}>
							{t('transition.turn_on')}
						</Button>
					</div>
				{/if}

				<div class="flex flex-col gap-2">
					{@render lane(from, tempoText(info.tail, analysing.tail), 'bg-primary')}
					{#if model}
						<TransitionTimeline
							{model}
							{style}
							{snap}
							{playheadMs}
							{curves}
							{curveKind}
							ownCurves={edits.curves !== null}
							customizing={customizing && !cut}
							oncurves={changeCurves}
							tailStatus={laneStatus(info.tail, analysing.tail)}
							headStatus={laneStatus(info.head, analysing.head)}
							onedit={edit}
						/>
					{/if}
					{@render lane(to, tempoText(info.head, analysing.head), 'bg-tertiary')}
				</div>

				<div class="flex flex-wrap items-center gap-1.5 text-xs">
					<span class="mr-1 text-sm font-medium">{summary}</span>
					{#each details as detail (detail)}
						<span class="rounded-full bg-on-surface/6 px-2.5 py-1 text-on-surface-variant">{detail}</span>
					{/each}
				</div>

				{#if model && !cut}
					<div class="flex flex-col gap-2">
						<Tabs.Root bind:value={curveTab}>
							<Tabs.List>
								{#each TABS as tab (tab)}
									<Tabs.Trigger value={tab}>{t(`transition.curve_${tab}` as TranslationKey)}</Tabs.Trigger>
								{/each}
							</Tabs.List>
						</Tabs.Root>
						<div class="flex flex-wrap gap-2">
							{#each PRESETS[curveTab] as p (p.id)}
								<Chip
									selected={preset === p.id}
									onclick={() => changeCurves(applyPreset(curveTab, p.id, curves))}
								>
									{t(`transition.preset_${p.id}` as TranslationKey)}
								</Chip>
							{/each}
							<Button
								variant={customizing ? 'default' : 'outline'}
								size="sm"
								aria-pressed={customizing}
								onclick={() => (customizing = !customizing)}
							>
								{t('transition.customize')}
							</Button>
						</div>
						{#if curveTab === 'eq'}
							<div class="flex flex-wrap gap-2">
								{#each KINDS.eq as kind (kind)}
									<Chip selected={band === kind} onclick={() => (band = kind)}>
										{t(`transition.curve_${kind}` as TranslationKey)}
									</Chip>
								{/each}
							</div>
						{/if}
						{#if customizing}
							<p class="text-xs text-muted-foreground">{t('transition.curve_hint')}</p>
						{/if}
					</div>
				{/if}

				{#if model}
					{@const m = model}
					<div class="flex flex-wrap gap-4">
						{#if !cut}
							{@render value(
								t('transition.length'),
								seconds(m.durationMs),
								(ms) => (edits.durationMs = clampDuration(m, m.durationMs + ms)),
								edits.durationMs === null ? undefined : () => (edits.durationMs = null)
							)}
						{/if}
						{@render value(
							t(cut ? 'transition.switch_at' : 'transition.end_at'),
							formatPosition(m.endMs),
							(ms) => (edits.endMs = clampEnd(m, m.endMs + ms)),
							edits.endMs === null ? undefined : () => (edits.endMs = null)
						)}
						{@render value(
							t('transition.start_at'),
							formatPosition(m.startMs),
							(ms) => (edits.startMs = clampStart(m, m.startMs + ms)),
							edits.startMs === null ? undefined : () => (edits.startMs = null)
						)}
					</div>
				{/if}

				<div>
					<h3 class="mb-2 text-label-lg text-primary">{t('settings.mix.style')}</h3>
					<div class="flex flex-wrap gap-2">
						<Chip selected={edits.style === null} onclick={() => pickStyle(null)}>
							{t('transition.auto')}{info.auto.style ? ` · ${styleName(info.auto.style)}` : ''}
						</Chip>
						{#each STYLES as s (s)}
							<Chip
								selected={edits.style === s}
								title={t(`settings.mix.style_${s.toLowerCase()}_desc` as TranslationKey)}
								onclick={() => pickStyle(s)}
							>
								{styleName(s)}
							</Chip>
						{/each}
					</div>
				</div>

				<label class="flex cursor-pointer items-center justify-between gap-6 text-sm font-medium">
					{t('transition.snap')}
					<Switch bind:checked={snap} />
				</label>
				{#if !cut}
					<label class="flex cursor-pointer items-center justify-between gap-6 text-sm font-medium">
						<span>
							{t('transition.match_tempo')}
							<span class="block text-xs font-normal text-muted-foreground">
								{confidentTempo(info.tail) && confidentTempo(info.head)
									? t('transition.match_tempo_desc')
									: t('transition.match_tempo_unknown')}
							</span>
						</span>
						<Switch bind:checked={edits.tempoMatch} />
					</label>
				{/if}
				<p class="text-xs leading-relaxed text-muted-foreground">
					{t('transition.hint')}
					{t('transition.note')}
				</p>
			</div>

			<div class="flex items-center gap-2 border-t px-6 py-4">
				<Button
					variant="ghost"
					disabled={!info.saved || busy}
					class="text-destructive"
					onclick={remove}
				>
					{t('common.delete')}
				</Button>
				<Button
					variant="ghost"
					disabled={!dirty || busy}
					onclick={() => (edits = editsOf(info!.saved))}
				>
					{t('common.reset')}
				</Button>
				<span class="flex-1"></span>
				<Button
					variant="outline"
					disabled={!model || busy || info.planned.source === 'OFF'}
					onclick={preview}
				>
					{t('transition.save_preview')}
				</Button>
				<Button disabled={!model || busy} onclick={save}>{t('common.save')}</Button>
			</div>
		{/if}
	</Dialog.Content>
</Dialog.Root>

<AlertDialog.Root bind:open={confirmDiscard}>
	<AlertDialog.Content>
		<AlertDialog.Header>
			<AlertDialog.Title>{t('transition.discard_title')}</AlertDialog.Title>
		</AlertDialog.Header>
		<AlertDialog.Footer>
			<AlertDialog.Cancel>{t('transition.keep_editing')}</AlertDialog.Cancel>
			<AlertDialog.Action onclick={close}>{t('transition.discard')}</AlertDialog.Action>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>
