<script lang="ts" module>
  // 24×24 line icons, as in Raven Suite (raven-suite: src/lib/Icon.svelte).
  export const PATHS: Record<string, string[]> = {
    friends: [
      'M9 11.2a3.3 3.3 0 1 0 0-6.6a3.3 3.3 0 1 0 0 6.6',
      'M3.2 19.6c.4-3.3 2.7-5.2 5.8-5.2s5.4 1.9 5.8 5.2',
      'M15.9 4.9a2.9 2.9 0 0 1 0 5.6',
      'M17.6 14.1c1.8.7 2.9 2.4 3.2 4.8',
    ],
    settings: ['M4 7h9', 'M17 7h3', 'M15 5v4', 'M4 17h3', 'M11 17h9', 'M9 15v4'],
    check: ['M5 12.5l4.5 4.5L19 7.5'],
  }
</script>

<script lang="ts">
  let { name, size = 16, stroke = 2 }: { name: string; size?: number; stroke?: number } = $props()
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width={stroke}
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
>
  {#each PATHS[name] ?? [] as d (d)}
    <path {d} />
  {/each}
</svg>

<style>
  svg {
    display: block;
    flex: none;
  }
</style>
