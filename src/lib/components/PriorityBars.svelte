<script lang="ts">
  import type { Priority } from "../types";

  let { priority }: { priority: Priority } = $props();

  // Height and count carry the level, so it reads without colour; only Critical
  // takes the time colour. Hidden from assistive tech: whoever renders this puts
  // the priority in words next to it or in the title of the row.
  const level = $derived({ Low: 1, Medium: 2, High: 3, Critical: 3 }[priority]);
</script>

<span class="prio-bars" class:critical={priority === "Critical"} data-priority={priority} aria-hidden="true">
  {#each [1, 2, 3] as n}<span class:on={n <= level}></span>{/each}
</span>

<style>
  .prio-bars {
    display: inline-flex;
    align-items: flex-end;
    gap: 2px;
    width: 13px;
    height: 12px;
    flex-shrink: 0;
  }

  .prio-bars span {
    width: 3px;
    border-radius: 1px;
    background: color-mix(in srgb, var(--text-secondary) 28%, transparent);
  }

  .prio-bars span:nth-child(1) { height: 4px; }
  .prio-bars span:nth-child(2) { height: 8px; }
  .prio-bars span:nth-child(3) { height: 12px; }
  .prio-bars .on { background: var(--text-secondary); }
  .critical .on { background: var(--time); }
</style>
