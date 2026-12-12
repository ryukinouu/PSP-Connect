<script lang="ts">
  // The top of the window: how things stand, the Friends page, and the menu.
  import Icon from './Icon.svelte'
  import type { Snapshot } from './types.ts'
  import { openMenu, toggleFriends, ui } from './ui.svelte.ts'

  let { s }: { s: Snapshot } = $props()

  function menu(e: MouseEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect()
    if (ui.menu) ui.menu = null
    else openMenu(r.right, r.bottom + 4, 'right')
  }
</script>

<header>
  <span class="dot {s.dot}"></span>
  <span class="text clip">{s.bar}</span>
  <button class="btn btn-quiet btn-icon" class:on={ui.page} aria-label="Friends" aria-pressed={ui.page} onclick={toggleFriends}>
    <Icon name="friends" size={18} stroke={1.7} />
    {#if s.friends.waiting > 0}<span class="news" aria-label="{s.friends.waiting} waiting"></span>{/if}
  </button>
  <button class="btn btn-quiet btn-icon" aria-label="Menu" aria-haspopup="menu" onclick={menu}>
    <Icon name="settings" size={18} stroke={1.7} />
  </button>
</header>

<style>
  header {
    display: flex;
    flex: none;
    align-items: center;
    gap: 6px;
    height: 48px;
    padding: 0 10px 0 14px;
  }
  .dot {
    flex: none;
    width: 8px;
    height: 8px;
    margin-right: 6px;
    border-radius: 50%;
    background: var(--text-3);
  }
  .dot.Green {
    background: var(--ok);
  }
  .dot.Amber {
    background: var(--warn);
  }
  .text {
    flex: 1;
    /* The parts of the line are set apart with spaces around a dot. */
    white-space: pre;
    font-size: 13px;
  }
  .btn {
    position: relative;
    color: var(--text);
  }
  .btn.on {
    background: rgb(255 255 255 / 0.12);
  }
  .news {
    position: absolute;
    top: 6px;
    right: 6px;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--accent);
  }
</style>
