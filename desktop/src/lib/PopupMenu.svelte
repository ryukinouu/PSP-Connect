<script lang="ts">
  // The menu at the top right (and on a right-click), and the small one under a friend's name.
  import { tick } from 'svelte'
  import Icon from './Icon.svelte'
  import { ui, type OpenMenu } from './ui.svelte.ts'
  import type { MenuId } from './words.ts'

  let { menu }: { menu: OpenMenu } = $props()

  let box: HTMLElement | undefined = $state()
  /** Where the menu is, once it is known how large it is: kept inside the window. */
  let place = $state({ left: 0, top: 0, shown: false })
  $effect(() => {
    if (!box) return
    const { width, height } = box.getBoundingClientRect()
    const left = menu.from === 'right' ? menu.x - width : menu.x
    place = {
      left: Math.max(6, Math.min(left, window.innerWidth - width - 6)),
      top: Math.max(6, Math.min(menu.y, window.innerHeight - height - 6)),
      shown: true,
    }
    // The keyboard goes to the menu once it shows (what is hidden takes none).
    void tick().then(() => box?.focus())
  })

  const close = () => (ui.menu = null)

  function pick(id: MenuId | undefined) {
    // (taken before the menu closes: `menu` is gone with it)
    const picked = menu.pick
    close()
    if (id) picked(id)
  }

  function key(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault()
      e.stopPropagation()
      close()
      return
    }
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return
    e.preventDefault()
    const items = [...(box?.querySelectorAll<HTMLButtonElement>('button:not(:disabled)') ?? [])]
    if (items.length === 0) return
    const at = items.indexOf(document.activeElement as HTMLButtonElement)
    const step = e.key === 'ArrowDown' ? 1 : -1
    items[at < 0 ? (step > 0 ? 0 : items.length - 1) : (at + step + items.length) % items.length].focus()
  }
</script>

<div class="veil" role="presentation" onmousedown={close} oncontextmenu={(e) => (e.preventDefault(), close())}></div>
<div
  class="menu"
  class:shown={place.shown}
  role="menu"
  tabindex="-1"
  bind:this={box}
  style:left="{place.left}px"
  style:top="{place.top}px"
  onkeydown={key}
>
  {#each menu.items as item, i (i)}
    {#if item.separator}
      <div class="separator" role="separator"></div>
    {:else}
      <button role={item.checked === undefined ? 'menuitem' : 'menuitemcheckbox'} aria-checked={item.checked} disabled={!item.enabled} onclick={() => pick(item.id)}>
        <span class="mark">{#if item.checked}<Icon name="check" size={13} stroke={2.4} />{/if}</span>
        <span class="clip">{item.label}</span>
      </button>
    {/if}
  {/each}
</div>

<style>
  .veil {
    position: fixed;
    inset: 0;
    z-index: 40;
  }
  .menu {
    position: fixed;
    z-index: 41;
    max-width: calc(100vw - 12px);
    max-height: calc(100vh - 12px);
    padding: 5px;
    overflow-y: auto;
    border: 1px solid var(--line-2);
    border-radius: 10px;
    outline: none;
    background: var(--ink-3);
    box-shadow: var(--shadow-pop);
    visibility: hidden;
  }
  .menu.shown {
    visibility: visible;
  }
  button {
    display: flex;
    align-items: center;
    width: 100%;
    height: 27px;
    padding: 0 14px 0 4px;
    border: 0;
    border-radius: 6px;
    background: none;
    color: var(--text);
    font-size: 13px;
    text-align: left;
    cursor: pointer;
  }
  button:not(:disabled):hover,
  button:not(:disabled):focus-visible {
    outline: none;
    background: rgb(255 255 255 / 0.09);
  }
  button:disabled {
    color: var(--text-3);
    cursor: default;
  }
  .mark {
    display: grid;
    flex: none;
    place-items: center;
    width: 22px;
    color: var(--accent);
  }
  .separator {
    height: 1px;
    margin: 4px 6px;
    background: var(--line-2);
  }
</style>
