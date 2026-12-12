<script lang="ts">
  // The one dialog: a question with its answers (Yes and No; OK), or something to read.
  import { answer, type Dialog } from './ui.svelte.ts'

  let { dialog }: { dialog: Dialog } = $props()

  let first: HTMLButtonElement | undefined = $state()
  $effect(() => first?.focus())

  function key(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault()
      answer(dialog.closed)
    }
  }
</script>

<svelte:window onkeydown={key} />

<div class="backdrop" role="presentation">
  <div class="dialog" role="alertdialog" aria-modal="true" aria-labelledby="dialog-title" aria-describedby="dialog-text">
    <h2 id="dialog-title">{dialog.title}</h2>
    <p id="dialog-text">{dialog.text}</p>
    <div class="buttons">
      {#each dialog.choices as choice, i (choice.label)}
        {#if i === 0}
          <button class="btn" class:btn-primary={choice.primary} class:btn-ghost={!choice.primary} bind:this={first} onclick={() => answer(choice.value)}>
            {choice.label}
          </button>
        {:else}
          <button class="btn" class:btn-primary={choice.primary} class:btn-ghost={!choice.primary} onclick={() => answer(choice.value)}>
            {choice.label}
          </button>
        {/if}
      {/each}
    </div>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 60;
    display: grid;
    place-items: center;
    background: rgb(4 5 8 / 0.62);
  }
  .dialog {
    width: min(470px, calc(100vw - 40px));
    max-height: calc(100vh - 32px);
    padding: 20px 22px;
    overflow-y: auto;
    border: 1px solid var(--line-2);
    border-radius: var(--radius-l);
    background: var(--ink-3);
    box-shadow: var(--shadow-pop);
  }
  h2 {
    margin-bottom: 10px;
    font-size: 16px;
    font-weight: 600;
  }
  p {
    color: var(--text-2);
    line-height: 1.5;
    white-space: pre-line;
    overflow-wrap: anywhere;
  }
  .buttons {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 20px;
  }
  .btn {
    min-width: 84px;
  }
</style>
