<script lang="ts">
  // While a PSP is connected: who plays on the game server, and the chat of the PSP's room.
  import type { Connected } from './types.ts'

  let { c }: { c: Connected } = $props()

  let chat: HTMLElement | undefined = $state()
  // The newest line is the one in view.
  $effect(() => {
    void c.chat.length
    chat?.scrollTo(0, chat.scrollHeight)
  })
</script>

<section>
  <h1>{c.title}</h1>
  <p class="body">{c.body}</p>

  {#if c.rows.length > 0}
    <div class="panel players">
      {#each c.rows as row, i (i)}
        {#if 'Game' in row}
          <div class="row game"><b class="clip">{row.Game[0]}</b><span class="count">{row.Game[1]}</span></div>
        {:else if 'Room' in row}
          <div class="row"><span class="name clip">{row.Room[0]}</span><span class="who">{row.Room[1]}</span></div>
        {:else if 'Lobby' in row}
          <div class="row quiet">{row.Lobby}</div>
        {:else}
          <div class="row note">{row.Note}</div>
        {/if}
      {/each}
    </div>
  {/if}

  {#if c.chat.length > 0}
    <div class="panel chat">
      <div class="row game"><b>Chat</b><span class="count clip">Written in the menu on the PSP (PS button)</span></div>
      <div class="lines" bind:this={chat}>
        {#each c.chat as said, i (i)}
          <div class="row"><span class="name clip" class:own={said.own}>{said.name}</span><span class="who">{said.text}</span></div>
        {/each}
      </div>
    </div>
  {/if}
</section>

<style>
  /* In the middle of the room there is, as a status screen is. */
  section {
    display: flex;
    flex-direction: column;
    justify-content: center;
    min-height: 100%;
    padding: 4px 0 14px;
  }
  h1 {
    font-size: 24px;
    font-weight: 600;
    text-align: center;
  }
  .body {
    margin: 12px 0 4px;
    color: var(--text-2);
    font-size: 15px;
    line-height: 1.45;
    text-align: center;
    white-space: pre-line;
  }
  .panel {
    margin-top: 16px;
    padding: 12px 16px;
  }
  .row {
    display: flex;
    align-items: baseline;
    gap: 12px;
    min-height: 26px;
    padding: 3px 0 3px 14px;
    line-height: 1.4;
  }
  .row.game {
    padding-left: 0;
  }
  .row.game:not(:first-child) {
    margin-top: 8px;
  }
  .row b {
    flex: 1;
    font-weight: 600;
  }
  .count {
    color: var(--text-3);
    font-size: 13px;
  }
  .name {
    flex: none;
    width: 148px;
    color: var(--text-3);
  }
  .name.own {
    color: var(--accent);
  }
  .who {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .quiet,
  .note {
    color: var(--text-3);
  }
  .note {
    justify-content: center;
    padding-left: 0;
  }
  .chat .name {
    width: 92px;
    padding-left: 0;
  }
  .chat .row {
    padding-left: 0;
  }
  /* The last lines of the chat; older ones scroll. */
  .lines {
    max-height: 104px;
    overflow-y: auto;
  }
</style>
