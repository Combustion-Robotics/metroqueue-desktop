<script lang="ts">
	// Two waveform lanes on one time axis: the end of the outgoing song on top, the start of the
	// incoming one below. What a drag means is in `timeline.ts`; this draws and listens.
	import type { MixAnalysis, TransitionStyle } from '$lib/api';
	import { dragPoint, pointAt, type CurveKind, type TransitionCurves } from '$lib/curves';
	import {
		axisToX,
		confidentTempo,
		drag,
		fit,
		hitTest,
		incomingToAxis,
		pan,
		transitionStart,
		zoom,
		type Edit,
		type Target,
		type Timeline,
		type View
	} from '$lib/timeline';

	let {
		model,
		style,
		snap,
		playheadMs,
		curves,
		curveKind,
		ownCurves,
		customizing,
		oncurves,
		tailStatus,
		headStatus,
		onedit
	}: {
		model: Timeline;
		style: TransitionStyle;
		snap: boolean;
		/** On the time axis; null while neither song plays. */
		playheadMs: number | null;
		curves: TransitionCurves;
		/** The one drawn. */
		curveKind: CurveKind;
		/** False while the curves only stand in for the style. */
		ownCurves: boolean;
		/** Its points can be dragged. */
		customizing: boolean;
		oncurves: (curves: TransitionCurves) => void;
		/** Shown in a lane without a waveform. */
		tailStatus: string | null;
		headStatus: string | null;
		onedit: (edit: Edit) => void;
	} = $props();

	const HEIGHT = 260;
	const GAP = 28;
	const LANE = (HEIGHT - GAP) / 2;
	const LOWER = LANE + GAP;
	const HANDLE_RADIUS = 14;
	const CURVE_INSET = 4;
	const CURVE_HEIGHT = LANE - 2 * CURVE_INSET;
	const POINT_RADIUS = 6;
	const SNAP_PX = 10;
	const MIN_BEAT_PX = 6;

	let canvas: HTMLCanvasElement;
	let width = $state(0);
	let view = $state<View | null>(null);
	// Follows the transition while the analyses move it, until the user takes hold of the timeline.
	let touched = $state(false);
	$effect(() => {
		if (width && !touched) view = fit(model, width);
	});

	/** Levels in 0..1 of the loudest step. */
	function levels(a: MixAnalysis | null) {
		if (!a?.waveform) return null;
		const bytes = Uint8Array.from(atob(a.waveform.data), (c) => c.charCodeAt(0));
		const peak = bytes.reduce((m, b) => Math.max(m, b), 1);
		return Array.from(bytes, (b) => b / peak);
	}
	const tailLevels = $derived(levels(model.tail));
	const headLevels = $derived(levels(model.head));

	// --- pointer ------------------------------------------------------------------------------------
	type Song = 'outgoing' | 'incoming';
	const SONGS: Song[] = ['outgoing', 'incoming'];
	const curveTop = (song: Song) => (song === 'outgoing' ? 0 : LOWER) + CURVE_INSET;
	type Point = { song: Song; index: number; curves: TransitionCurves };
	let held: { target: Target; point: Point | null; x: number; y: number; lastX: number; model: Timeline } | null =
		null;
	let hover = $state<Target | 'point'>('pan');
	let dragging = $state(false);

	const at = (e: MouseEvent) => {
		const r = canvas.getBoundingClientRect();
		return { x: e.clientX - r.left, y: e.clientY - r.top };
	};
	const targetAt = (e: MouseEvent, v: View) => {
		const { x, y } = at(e);
		return hitTest(model, v, x, y >= LOWER, HANDLE_RADIUS);
	};
	/** The curve point under the pointer; the gap between the lanes belongs to the handles. */
	function curvePointAt(e: MouseEvent, v: View): Point | null {
		const { x, y } = at(e);
		if (!customizing || (y > LANE && y < LOWER)) return null;
		const song = y < LOWER ? 'outgoing' : 'incoming';
		const curve = curves[song][curveKind];
		const index = pointAt(model, curve, v, x, y, curveTop(song), CURVE_HEIGHT, HANDLE_RADIUS);
		return index === null ? null : { song, index, curves };
	}
	function dragCurve(from: Timeline, { song, index, curves }: Point, dx: number, dy: number, v: View) {
		const snapMs = snap ? SNAP_PX / v.pxPerMs : 0;
		const curve = curves[song][curveKind];
		const outgoing = song === 'outgoing';
		const moved = dragPoint(from, curve, index, dx / v.pxPerMs, -dy / CURVE_HEIGHT, outgoing, snapMs);
		oncurves({ ...curves, [song]: { ...curves[song], [curveKind]: moved } });
	}
	function down(e: PointerEvent) {
		if (e.button !== 0 || !view) return;
		canvas.setPointerCapture(e.pointerId);
		touched = true;
		const { x, y } = at(e);
		held = { target: targetAt(e, view), point: curvePointAt(e, view), x, y, lastX: x, model };
		dragging = true;
	}
	function move(e: PointerEvent) {
		if (!view) return;
		if (!held) {
			hover = curvePointAt(e, view) ? 'point' : targetAt(e, view);
			return;
		}
		const { x, y } = at(e);
		if (held.point) {
			if (x !== held.x || y !== held.y) dragCurve(held.model, held.point, x - held.x, y - held.y, view);
		} else if (held.target === 'pan') view = pan(view, model, width, held.lastX - x);
		// From where the drag began: adding up steps would never get out of a snap.
		else if (x !== held.x)
			onedit(
				drag(held.model, held.target, (x - held.x) / view.pxPerMs, snap ? SNAP_PX / view.pxPerMs : 0)
			);
		held.lastX = x;
	}
	function up() {
		held = null;
		dragging = false;
	}
	function wheel(e: WheelEvent) {
		if (!view) return;
		e.preventDefault();
		touched = true;
		const sideways = e.shiftKey ? e.deltaX || e.deltaY : e.deltaX;
		view = sideways
			? pan(view, model, width, sideways)
			: zoom(view, model, width, Math.exp(-e.deltaY / 400), at(e).x);
	}
	const cursor = $derived(
		hover === 'point' || hover === 'pan' || hover === 'incoming' ? (dragging ? 'grabbing' : 'grab') : 'ew-resize'
	);

	// --- drawing ------------------------------------------------------------------------------------
	$effect(() => {
		if (view && width) draw(view);
	});

	function draw(v: View) {
		const ratio = window.devicePixelRatio || 1;
		canvas.width = Math.round(width * ratio);
		canvas.height = Math.round(HEIGHT * ratio);
		const c = canvas.getContext('2d')!;
		c.scale(ratio, ratio);
		const css = getComputedStyle(canvas);
		const role = (name: string) => css.getPropertyValue(`--md-sys-color-${name}`).trim();
		const outgoing = role('primary');
		const incoming = role('tertiary');
		const text = role('on-surface');
		const m = model;
		const x0 = axisToX(v, transitionStart(m));
		const x1 = axisToX(v, m.endMs);

		const faded = (alpha: number, paint: () => void) => {
			c.globalAlpha = alpha;
			paint();
			c.globalAlpha = 1;
		};
		const rect = (x: number, y: number, w: number, h: number, color: string) => {
			c.fillStyle = color;
			c.fillRect(x, y, w, h);
		};
		const line = (x: number, top: number, bottom: number, color: string, w = 2) =>
			rect(x - w / 2, top, w, bottom - top, color);

		for (const top of [0, LOWER]) {
			c.fillStyle = role('surface-container-highest');
			c.beginPath();
			c.roundRect(0, top, width, LANE, 12);
			c.fill();
		}
		faded(0.1, () => rect(x0, 0, x1 - x0, HEIGHT, outgoing));

		const beats = (a: MixAnalysis | null, offsetMs: number, top: number) => {
			if (!confidentTempo(a)) return;
			const beatPx = (60_000 / a.bpm) * v.pxPerMs;
			if (beatPx < MIN_BEAT_PX) return;
			const phase = axisToX(v, a.beatPhaseMs + offsetMs);
			faded(0.15, () => {
				for (let x = phase - Math.floor(phase / beatPx) * beatPx; x < width; x += beatPx)
					line(x, top, top + LANE, text, 1);
			});
		};
		const incomingAt = incomingToAxis(m, 0);
		beats(m.tail, 0, 0);
		beats(m.head, incomingAt, LOWER);

		/** The waveform, in the song's colour where it is heard. */
		const wave = (
			a: MixAnalysis | null,
			steps: number[] | null,
			offsetMs: number,
			top: number,
			heard: [number, number],
			color: string
		) => {
			if (!a?.waveform || !steps) return;
			const { startMs, stepMs } = a.waveform;
			const mid = top + LANE / 2;
			const path = new Path2D();
			const x = (i: number) => axisToX(v, startMs + offsetMs + (i + 0.5) * stepMs);
			const half = (LANE / 2) * 0.85;
			path.moveTo(x(0), mid);
			steps.forEach((level, i) => path.lineTo(x(i), mid - level * half));
			for (let i = steps.length - 1; i >= 0; i--) path.lineTo(x(i), mid + steps[i] * half);
			path.closePath();
			c.fillStyle = text;
			faded(0.16, () => c.fill(path));
			c.save();
			c.beginPath();
			c.rect(heard[0], top, heard[1] - heard[0], LANE);
			c.clip();
			c.fillStyle = color;
			faded(0.55, () => c.fill(path));
			c.restore();
		};
		wave(m.tail, tailLevels, 0, 0, [0, Math.max(0, x1)], outgoing);
		wave(m.head, headLevels, incomingAt, LOWER, [x0, Math.max(x0, width)], incoming);

		// What the style does during the overlap.
		const triangle = (points: [number, number][], color: string) => {
			c.beginPath();
			for (const [x, y] of points) c.lineTo(x, y);
			c.fillStyle = color;
			faded(0.2, () => c.fill());
		};
		if (!ownCurves && (style === 'FILTER' || style === 'RISE')) {
			// The outgoing song loses its lows as the sweep rises.
			triangle([[x0, LANE], [x1, 0], [x1, LANE]], text);
			// The incoming song's highs open up, or its bass is held back until the drop.
			if (style === 'FILTER') triangle([[x0, LOWER], [x1, LOWER], [x0, HEIGHT]], text);
			else faded(0.2, () => rect(x0, HEIGHT - LANE * 0.35, x1 - x0, LANE * 0.35, text));
		} else if (style === 'ECHO') {
			const echoMs = confidentTempo(m.tail) ? (60_000 / m.tail.bpm) * 0.75 : 375;
			if (echoMs * v.pxPerMs >= MIN_BEAT_PX)
				for (let ms = echoMs; ms < m.durationMs; ms += echoMs) {
					const half = (LANE / 2) * 0.7 * (1 - ms / m.durationMs);
					const x = x0 + ms * v.pxPerMs;
					faded(0.5, () => line(x, LANE / 2 - half, LANE / 2 + half, text));
				}
		}

		// The volume of each song: an equal-power fade, as the player plays it.
		const curveY = (song: Song, value: number) => curveTop(song) + CURVE_HEIGHT * (1 - value);
		const volume = (song: Song, gain: (p: number) => number, color: string) => {
			const y = (g: number) => curveY(song, g);
			c.beginPath();
			c.moveTo(0, y(gain(0)));
			for (let i = 0; i <= 32; i++) c.lineTo(x0 + ((x1 - x0) * i) / 32, y(gain(i / 32)));
			c.lineTo(width, y(gain(1)));
			c.strokeStyle = color;
			c.lineWidth = 2;
			c.stroke();
		};
		/** A drawn curve, untouched (top) where the song plays on its own. */
		const drawnCurve = (song: Song, color: string) => {
			const points = curves[song][curveKind];
			const pointX = (t: number) => x0 + (x1 - x0) * t;
			c.beginPath();
			if (song === 'outgoing') c.moveTo(0, curveY(song, 1));
			else c.moveTo(x0, curveY(song, points[0].v));
			for (const p of points) c.lineTo(pointX(p.t), curveY(song, p.v));
			c.lineTo(x1, curveY(song, points[2].v));
			if (song === 'incoming') c.lineTo(width, curveY(song, 1));
			c.strokeStyle = color;
			c.lineWidth = 2;
			c.stroke();
		};
		const colors = { outgoing, incoming };
		if (m.cut || (!ownCurves && !customizing && curveKind === 'volume')) {
			volume('outgoing', (p) => Math.cos((p * Math.PI) / 2), outgoing);
			volume('incoming', (p) => Math.sin((p * Math.PI) / 2), incoming);
		} else for (const song of SONGS) drawnCurve(song, colors[song]);

		const handle = (x: number, color: string) => {
			line(x, 0, HEIGHT, color);
			c.fillStyle = color;
			c.beginPath();
			c.roundRect(x - 6, LANE + 3, 12, GAP - 6, 6);
			c.fill();
		};
		if (!m.cut) handle(x0, incoming);
		handle(x1, outgoing);

		if (!customizing) return;
		for (const song of SONGS)
			for (const p of curves[song][curveKind]) {
				c.beginPath();
				c.arc(x0 + (x1 - x0) * p.t, curveY(song, p.v), POINT_RADIUS, 0, 2 * Math.PI);
				c.fillStyle = colors[song];
				c.fill();
				c.strokeStyle = role('surface');
				c.lineWidth = 2;
				c.stroke();
			}
	}

	const playheadX = $derived(
		view && playheadMs !== null ? axisToX(view, playheadMs) : -1
	);
</script>

{#snippet status(text: string | null, top: number)}
	{#if text}
		<p
			class="pointer-events-none absolute inset-x-0 flex items-center justify-center text-xs text-muted-foreground"
			style="top:{top}px;height:{LANE}px"
		>
			{text}
		</p>
	{/if}
{/snippet}

<!-- The canvas is for the pointer; the buttons under it set the same values from the keyboard. -->
<div class="relative overflow-hidden" style="height:{HEIGHT}px" bind:clientWidth={width}>
	<canvas
		bind:this={canvas}
		class="block size-full touch-none"
		style="cursor:{cursor}"
		aria-hidden="true"
		onpointerdown={down}
		onpointermove={move}
		onpointerup={up}
		onpointercancel={up}
		ondblclick={() => (view = fit(model, width))}
		{@attach (node) => {
			// Not `onwheel`: Svelte's is passive, and the page would scroll along.
			node.addEventListener('wheel', wheel, { passive: false });
			return () => node.removeEventListener('wheel', wheel);
		}}
	></canvas>
	{@render status(tailStatus, 0)}
	{@render status(headStatus, LOWER)}
	{#if playheadX >= 0 && playheadX <= width}
		<div
			class="pointer-events-none absolute inset-y-0 left-0 w-0.5 bg-on-surface"
			style="transform:translateX({playheadX}px)"
		></div>
	{/if}
</div>
