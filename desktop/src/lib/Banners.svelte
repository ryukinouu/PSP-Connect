<script lang="ts">
  // Over every page: a friend invites into their game, or asks to be invited.
  import type { Banner } from './types.ts'
  import { bannerNo, bannerYes } from './ui.svelte.ts'
  import { bannerWords, shownBanners } from './words.ts'

  let { banners }: { banners: Banner[] } = $props()
</script>

{#each shownBanners(banners) as { banner, more }, i (i)}
  {@const words = bannerWords(banner)}
  <div class="banner" role="status">
    <span class="text"><b>{words.text}</b>{#if more}<span class="more">{more}</span>{/if}</span>
    <button class="btn btn-primary btn-s" onclick={() => void bannerYes(banner)}>{words.yes}</button>
    <button class="btn btn-ghost btn-s" onclick={() => bannerNo(banner)}>{words.no}</button>
  </div>
{/each}

<style>
  .banner {
    display: flex;
    flex: none;
    align-items: center;
    gap: 8px;
    min-height: 48px;
    margin: 4px var(--side) 4px;
    padding: 6px 12px;
    border-radius: 8px;
    background: rgb(167 139 250 / 0.16);
  }
  .text {
    flex: 1;
    min-width: 0;
    line-height: 1.3;
    overflow-wrap: anywhere;
  }
  b {
    font-weight: 600;
  }
  .more {
    margin-left: 12px;
    color: var(--text-2);
  }
  .btn {
    flex: none;
    min-width: 92px;
  }
</style>
