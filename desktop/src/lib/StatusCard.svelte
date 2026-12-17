<script lang="ts">
  // A status screen: what is the matter, what to do, and at most one button.
  import type { Card } from './types.ts'
  import { runCard } from './ui.svelte.ts'

  let { card, notice }: { card: Card; notice: string | null } = $props()
</script>

<section>
  <h1>{card.title}</h1>
  {#if card.body}<p class="body">{card.body}</p>{/if}
  {#if notice}<p class="amber notice">{notice}</p>{/if}
  {#if card.action}
    {@const [label, action] = card.action}
    <button class="btn btn-primary action" onclick={() => runCard(action)}>{label}</button>
  {/if}
</section>

<style>
  section {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    min-height: 100%;
    padding: 8px 0 20px;
    text-align: center;
  }
  h1 {
    font-size: 24px;
    font-weight: 600;
  }
  p {
    max-width: 100%;
    margin-top: 12px;
    font-size: 15px;
    line-height: 1.45;
    white-space: pre-line;
    overflow-wrap: anywhere;
  }
  .body {
    color: var(--text-2);
  }
  .notice {
    font-size: 14px;
  }
  .action {
    min-width: 190px;
    height: 38px;
    margin-top: 22px;
  }
</style>
