<!-- FireDrone: the AI note on this flight, if FireDrone Fleet wrote one
     (see $lib/utils/flightNote). Folded to its headline; nothing without a note. -->
<script lang="ts">
	import { type FlightNote, getFlightNote, verdictStyle, evidenceText } from '$lib/utils/flightNote';

	let { logId } = $props<{ logId: string }>();
	let note = $state<FlightNote | null>(null);

	// again when another log is opened in the same page, and never one log's note under another
	$effect(() => {
		const id = logId;
		note = null;
		getFlightNote(id).then((n) => {
			if (id === logId) note = n;
		});
	});

	const written = $derived(note?.written_at ? new Date(note.written_at * 1000).toLocaleDateString() : '');
</script>

{#if note}
	<details class="group rounded-lg border border-gray-200 bg-white text-sm text-gray-700">
		<summary class="flex cursor-pointer list-none flex-wrap items-center gap-x-2 gap-y-1 px-3 py-2 [&::-webkit-details-marker]:hidden">
			<svg class="size-3.5 shrink-0 text-gray-400 transition-transform group-open:rotate-90" fill="none" viewBox="0 0 24 24" stroke-width="2.5" stroke="currentColor" aria-hidden="true">
				<path stroke-linecap="round" stroke-linejoin="round" d="M8.25 4.5l7.5 7.5-7.5 7.5" />
			</svg>
			<span
				class="rounded-md bg-gray-100 px-1.5 py-0.5 text-xs font-medium text-gray-600"
				title="Written by Claude from this flight's numbers, flags and changes, in FireDrone Fleet. Fleet checked that each finding names data of this flight; what it makes of them is its reading, not a measurement."
				>AI note</span
			>
			<span class="rounded-md px-1.5 py-0.5 text-xs font-medium {verdictStyle(note.verdict)}">{note.verdict_text}</span>
			<span class="min-w-0 flex-1 basis-64 text-gray-900">{note.headline}</span>
		</summary>
		<div class="space-y-3 border-t border-gray-200 px-3 py-3">
			{#each note.findings as f}
				<div>
					<p>
						<span class="font-semibold text-gray-900">{f.title}</span>
						{#if f.confidence}<span class="text-gray-500"> · {f.confidence} confidence</span>{/if}
					</p>
					<p>
						{f.explanation}
						{#if f.check}<span class="text-gray-500"> Check:</span> {f.check}{/if}
					</p>
					{#if f.evidence.length > 0}
						<p class="text-xs text-gray-500">{f.evidence.map(evidenceText).join(' · ')}</p>
					{/if}
				</div>
			{/each}
			{#each note.suggestions as s}
				<div>
					<p>
						<span class="font-semibold text-gray-900">Suggestion, not applied:</span>
						<span class="font-mono">{s.parameter}</span>
						{s.current} → {s.suggested}
						{#if s.confidence}<span class="text-gray-500"> · {s.confidence} confidence</span>{/if}
					</p>
					<p>{s.reason}</p>
				</div>
			{/each}
			<p class="text-xs text-gray-500">
				Written by Claude{note.model ? ` (${note.model})` : ''}{written ? `, ${written}` : ''}, from this flight's numbers,
				flags and changes; the values shown are from the flight's data.
				{#if note.url}<a href={note.url} class="text-indigo-600 hover:text-indigo-500">The flags and what it was written from, in Fleet</a>{/if}
			</p>
		</div>
	</details>
{/if}
