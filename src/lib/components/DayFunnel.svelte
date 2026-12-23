<script lang="ts">
  import { t } from "../i18n.svelte";
  import { hhmm } from "../datetime";
  import { DAY_START, DAY_END, band, clampHour, meridian, pointAt, ring, type Span } from "../dayFunnel";

  let { blocks, now }: { blocks: (Span & { color: string })[]; now: Date } = $props();

  const hours = Array.from({ length: DAY_END - DAY_START + 1 }, (_, i) => DAY_START + i);
  const angles = Array.from({ length: 16 }, (_, i) => (i / 16) * 2 * Math.PI);

  const at = $derived(clampHour(now.getHours() + now.getMinutes() / 60));
  // The pointer to the current moment hangs off the right side of its ring.
  const mark = $derived(pointAt(at, 0));
  // Kept inside the drawing: early in the day the ring reaches the right edge, near
  // midnight it reaches the bottom.
  const tip = $derived({ x: Math.min(mark.x + 54, 134), y: Math.min(mark.y + 34, 182) });
  const end = pointAt(DAY_END, Math.PI);
</script>

<svg viewBox="-186 -116 372 308" fill="none" role="img"
  aria-label={t("День воронкой: каждое кольцо это час, цветные пояса это блоки, яркое кольцо это сейчас")}>
  {#each blocks as b}
    <path d={band(b.from, b.to)} fill={b.color} fill-rule="evenodd" opacity={b.to <= at ? 0.4 : 0.8} />
  {/each}
  <!-- What is behind stays, only fainter: the day is one shape, not two. -->
  {#each hours as h}
    <path class="wire" d={ring(h)} opacity={h < at ? 0.26 : 0.7} />
  {/each}
  {#each angles as a}
    <path class="wire" d={meridian(a, DAY_START, at)} opacity="0.2" />
    <path class="wire" d={meridian(a, at, DAY_END)} opacity="0.5" />
  {/each}
  <path class="now" d={ring(at)} stroke-width="3" />
  <circle cx={mark.x} cy={mark.y} r="4" />
  <path class="now" d="M{mark.x} {mark.y}L{tip.x - 10} {tip.y}H{tip.x}" />
  <text class="now-label" x={tip.x + 5} y={tip.y + 5}>{hhmm(now)}</text>
  <text x="126" y="-8">0{DAY_START}:00</text>
  <text x={end.x - 6} y={end.y - 6} text-anchor="end">{DAY_END}:00</text>
</svg>

<style>
  svg { display: block; width: 100%; height: auto; max-height: 288px; }
  .wire { stroke: var(--text-primary); }
  .now { stroke: var(--time); }
  circle { fill: var(--time); }
  text { font-family: var(--font-mono); font-size: 14px; fill: var(--text-secondary); }
  .now-label { font-size: 15px; font-weight: 500; fill: var(--time); }
</style>
