// BPM and key of songs (`mix/tempo_key.rs`), for song rows, and what Smart Reorder tells the user.
import * as api from './api';
import type { SongItem } from './api';
import { t } from './i18n.svelte';

/** videoId → "124 · 8A", or "" when neither is clear. Missing: not looked up, or not analysed. */
const labels: Record<string, string> = $state({});

export const tempoKeyOf = (videoId: string) => labels[videoId];

let started = false;
let batch: SongItem[] = [];

/** Look up a song that came on screen. Rows mounted together share one call. */
export function lookUpTempoKey(song: SongItem) {
	if (!started) {
		started = true;
		api.onTempoKey((id, label) => (labels[id] = label));
	}
	if (labels[song.video_id] !== undefined) return;
	if (!batch.length) {
		queueMicrotask(() => {
			const songs = batch;
			batch = [];
			fetchLabels(songs, false);
		});
	}
	batch.push(song);
}

/** Have a song analysed in the background, unless it already was. */
export function analyseTempoKey(song: SongItem) {
	if (labels[song.video_id] === undefined) fetchLabels([song], true);
}

function fetchLabels(songs: SongItem[], analyse: boolean) {
	api.tempoKeys(songs, analyse).then((found) => Object.assign(labels, found), () => {});
}

export function smartReorderMessage({ changed, missing }: api.SmartOrder): string {
	if (!changed) return t(missing ? 'toasts.smart_analysing' : 'toasts.smart_unchanged');
	if (!missing) return t('toasts.smart_done');
	return missing === 1
		? t('toasts.smart_missing_one')
		: t('toasts.smart_missing', { count: missing });
}
