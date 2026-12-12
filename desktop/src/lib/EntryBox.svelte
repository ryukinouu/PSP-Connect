<script lang="ts">
  // A box the window asks something in: a join code, a friend's code, or the name for friends.
  import { closeEntry, submitEntry, ui, type Entry } from './ui.svelte.ts'
  import { entryWords } from './words.ts'

  let { entry, friendsOn, nameMax }: { entry: Entry; friendsOn: boolean; nameMax: number } = $props()
  const words = $derived(entryWords(entry.kind, friendsOn, nameMax))

  let input: HTMLInputElement | undefined = $state()
  // The box has the keyboard; what it starts with (a pasted code, the name in use) is selected,
  // so typing replaces it.
  let filled = false
  $effect(() => {
    if (!input) return
    input.focus()
    if (!filled && entry.text !== '') {
      filled = true
      input.select()
    }
  })

  function typed(e: Event) {
    const el = e.currentTarget as HTMLInputElement
    filled = true
    entry.text = words.upper ? el.value.toUpperCase() : el.value
    entry.error = null
  }

  function key(e: KeyboardEvent) {
    if (ui.dialog || ui.menu) return
    if (e.key === 'Enter') {
      e.preventDefault()
      void submitEntry()
    } else if (e.key === 'Escape') {
      e.preventDefault()
      closeEntry()
    }
  }
</script>

<section>
  <h1>{words.title}</h1>
  <p class="body">{words.body}</p>
  <input
    bind:this={input}
    class:upper={words.upper}
    type="text"
    value={entry.text}
    placeholder={words.cue}
    maxlength={words.limit}
    spellcheck="false"
    autocomplete="off"
    autocapitalize="off"
    aria-label={words.title}
    oninput={typed}
    onkeydown={key}
  />
  {#if entry.error}<p class="amber error" role="alert">{entry.error}</p>{/if}
  <div class="buttons">
    <button class="btn btn-primary" onclick={() => void submitEntry()}>{words.button}</button>
    <button class="btn btn-ghost" onclick={closeEntry}>Cancel</button>
  </div>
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
    font-size: 22px;
    font-weight: 600;
  }
  p {
    margin-top: 12px;
    font-size: 15px;
    line-height: 1.45;
    overflow-wrap: anywhere;
  }
  .body {
    color: var(--text-2);
  }
  input {
    width: min(520px, 100%);
    height: 46px;
    margin-top: 18px;
    padding: 0 14px;
    border: 1px solid transparent;
    border-radius: 8px;
    outline: none;
    background: rgb(255 255 255 / 0.09);
    color: var(--text);
    font-size: 17px;
    text-align: center;
  }
  input:focus {
    border-color: var(--accent);
  }
  input::placeholder {
    color: var(--text-3);
  }
  .error {
    margin-top: 10px;
    font-size: 14px;
  }
  .buttons {
    display: flex;
    gap: 12px;
    margin-top: 20px;
  }
  .buttons .btn {
    width: 150px;
    height: 38px;
  }
</style>
