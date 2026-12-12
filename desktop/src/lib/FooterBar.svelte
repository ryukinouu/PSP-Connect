<script lang="ts">
  // The foot of the window: a quiet line, or the panel of hosting and joining with the join code.
  import type { Footer } from './types.ts'
  import { copyCode } from './ui.svelte.ts'
  import { codePieces } from './words.ts'

  let { footer }: { footer: Footer } = $props()
</script>

{#if 'Hint' in footer}
  <footer class="hint">{footer.Hint}</footer>
{:else}
  {@const p = footer.Panel}
  <footer class="panel">
    <div class="head"><b class="clip">{p.title}</b><span class="right">{p.right}</span></div>
    {#if p.code}
      <div class="code">
        <span class="mono" aria-label="Join code">{#each codePieces(p.code) as piece, i (i)}<span>{piece}</span>{/each}</span>
        <button class="btn btn-primary" onclick={() => void copyCode('join')}>Copy</button>
      </div>
    {/if}
    {#each p.lines as line, i (i)}
      <div class="line">{line}</div>
    {/each}
    {#if p.warning}<div class="amber line">{p.warning}</div>{/if}
  </footer>
{/if}

<style>
  footer {
    flex: none;
    margin: 0 var(--side) 16px;
  }
  .hint {
    margin-bottom: 18px;
    color: var(--text-3);
    font-size: 13px;
    line-height: 1.4;
    text-align: center;
  }
  .panel {
    padding: 12px 14px 13px;
  }
  .head {
    display: flex;
    align-items: baseline;
    gap: 12px;
    line-height: 24px;
  }
  .head b {
    flex: 1;
    font-weight: 600;
  }
  .right {
    flex: none;
    color: var(--text-3);
    font-size: 13px;
  }
  .code {
    display: flex;
    align-items: center;
    gap: 16px;
    margin: 6px 0 8px;
  }
  .code .mono {
    flex: 1;
    min-width: 0;
    font-size: 16px;
    font-weight: 700;
    line-height: 22px;
    letter-spacing: 0.02em;
  }
  /* The code breaks only between its groups. */
  .code .mono span {
    display: inline-block;
  }
  .code .btn {
    flex: none;
    width: 84px;
    height: 34px;
  }
  .line {
    color: var(--text-2);
    line-height: 1.45;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .line.amber {
    margin-top: 3px;
    color: var(--warn);
    font-size: 13px;
  }
</style>
