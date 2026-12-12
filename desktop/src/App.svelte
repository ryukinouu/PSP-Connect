<script lang="ts">
  // The window: the bar, the banners, what stands in the middle (a box that asks something,
  // the Friends page, the players and the chat, or a status screen), the footer, and what
  // floats above them (the toast, the menu, a dialog).
  import { onMount } from 'svelte'
  import AskDialog from './lib/AskDialog.svelte'
  import Banners from './lib/Banners.svelte'
  import Bar from './lib/Bar.svelte'
  import ConnectedView from './lib/ConnectedView.svelte'
  import EntryBox from './lib/EntryBox.svelte'
  import FooterBar from './lib/FooterBar.svelte'
  import FriendsPage from './lib/FriendsPage.svelte'
  import PopupMenu from './lib/PopupMenu.svelte'
  import StatusCard from './lib/StatusCard.svelte'
  import { closeEntry, openMenu, runCard, start, ui } from './lib/ui.svelte.ts'
  import { footerFor } from './lib/words.ts'

  onMount(() => void start())

  function key(e: KeyboardEvent) {
    if (ui.dialog || ui.menu) return
    if (e.key === 'Escape') {
      closeEntry()
    } else if ((e.key === 'Enter' || e.key === ' ') && !ui.page && !ui.entry) {
      // Enter and Space press the status screen's button, unless another button has the keyboard.
      const on = document.activeElement
      const action = ui.snap?.card?.action
      if (action && (!on || on === document.body)) {
        e.preventDefault()
        runCard(action[1])
      }
    }
  }

  /** A right-click anywhere opens the menu; in a box it is the system's own (Paste). */
  function rightClick(e: MouseEvent) {
    if (e.target instanceof HTMLInputElement) return
    e.preventDefault()
    openMenu(e.clientX, e.clientY)
  }
</script>

<svelte:window onkeydown={key} />

{#if ui.snap}
  {@const s = ui.snap}
  <div class="window" role="presentation" oncontextmenu={rightClick}>
    <Bar {s} />
    <Banners banners={s.friends.banners} />
    <main>
      <div class="middle">
        {#if ui.entry}
          {#key ui.entry.kind}
            <EntryBox entry={ui.entry} friendsOn={s.friends.on} nameMax={s.name_max} />
          {/key}
        {:else if ui.page}
          <FriendsPage page={s.friends.page} shortCode={s.friends.short_code} />
        {:else if s.connected}
          <ConnectedView c={s.connected} />
        {:else if s.card}
          <StatusCard card={s.card} notice={s.notice} />
        {/if}
      </div>
      {#if ui.toast !== null}
        <div class="toasts">
          {#key ui.toast}
            <div class="toast" role="status">{ui.toast}</div>
          {/key}
        </div>
      {/if}
    </main>
    <FooterBar footer={footerFor(s, ui.page && !ui.entry)} />
  </div>
  {#if ui.menu}<PopupMenu menu={ui.menu} />{/if}
  {#if ui.dialog}<AskDialog dialog={ui.dialog} />{/if}
{/if}

<style>
  .window {
    display: flex;
    flex-direction: column;
    height: 100vh;
    background: var(--ink-0);
  }
  main {
    position: relative;
    flex: 1;
    min-height: 0;
  }
  .middle {
    height: 100%;
    padding: 0 var(--side);
    overflow-y: auto;
  }
  /* A short message, over the foot of the middle. */
  .toasts {
    position: absolute;
    right: 20px;
    bottom: 12px;
    left: 20px;
    display: flex;
    justify-content: center;
    pointer-events: none;
  }
  .toast {
    padding: 8px 18px;
    border-radius: 18px;
    background: var(--ink-4);
    box-shadow: 0 8px 24px -10px rgb(0 0 0 / 0.8);
    font-weight: 600;
    line-height: 1.35;
    text-align: center;
    animation: toast-in 0.16s ease-out;
  }
  @keyframes toast-in {
    from {
      opacity: 0;
      transform: translateY(6px);
    }
  }
</style>
