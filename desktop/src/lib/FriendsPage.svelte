<script lang="ts">
  // The Friends page: this PC's friend code, the friends with what they do, and the buttons
  // that invite them or ask to join.
  import type { FriendsPage, Person } from './types.ts'
  import { aboutPro, copyCode, friendButton, friendMenu, openEntry } from './ui.svelte.ts'
  import { lockedLabel, shortCode as short } from './words.ts'

  let { page, shortCode }: { page: FriendsPage; shortCode: string | null } = $props()

  function nameMenu(e: MouseEvent, person: Person) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect()
    friendMenu(person, short(person.code), r.left, r.bottom + 2)
  }
</script>

{#if 'Off' in page}
  <section class="off">
    <h1>{page.Off.title}</h1>
    <p>{page.Off.body}</p>
    <button class="btn btn-primary" onclick={() => void openEntry('Name')}>{page.Off.button}</button>
  </section>
{:else}
  {@const on = page.On}
  <section class="on">
    <div class="label">Your friend code</div>
    <div class="code">
      <span class="mono">{shortCode ?? on.code}</span>
      <button class="btn btn-ghost btn-s copy" onclick={() => void copyCode('friend')}>Copy</button>
      <span class="gap"></span>
      <button
        class="btn btn-s add"
        class:btn-primary={!on.add_locked}
        class:btn-ghost={on.add_locked}
        onclick={() => (on.add_locked ? void aboutPro() : void openEntry('Friend'))}
      >
        {lockedLabel('Add a friend', on.add_locked)}
      </button>
    </div>
    <div class="label">Friends see you as {on.name}</div>
    {#if on.hint}<div class="hint">{on.hint}</div>{/if}
    {#if on.problem}<div class="amber hint">{on.problem}</div>{/if}

    <div class="panel list">
      {#each on.rows as row, i (i)}
        {#if 'Section' in row}
          <div class="section">{row.Section}</div>
        {:else if 'Note' in row}
          <div class="note">{row.Note}</div>
        {:else}
          {@const p = row.Person}
          <div class="person">
            {#if p.online !== null}<span class="dot" class:online={p.online}></span>{/if}
            {#if p.friend}
              <button class="name clip" class:away={p.online === false} aria-haspopup="menu" onclick={(e) => nameMenu(e, p)}>
                {p.name}
              </button>
            {:else}
              <span class="name clip">{p.name}</span>
            {/if}
            <span class="detail clip">{p.detail}</span>
            {#each p.buttons as b (b.label)}
              <button
                class="btn btn-s act"
                class:btn-primary={b.primary && !b.locked}
                class:btn-ghost={!b.primary || b.locked}
                onclick={() => void friendButton(p, b)}
              >
                {lockedLabel(b.label, b.locked)}
              </button>
            {/each}
          </div>
        {/if}
      {/each}
    </div>

    {#if on.pro_note}
      <div class="pro">
        <span>{on.pro_note}</span>
        <button class="btn btn-ghost btn-s" onclick={() => void aboutPro()}>About Pro</button>
      </div>
    {/if}
  </section>
{/if}

<style>
  .off {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    min-height: 100%;
    padding: 8px 0 20px;
    text-align: center;
  }
  .off h1 {
    font-size: 24px;
    font-weight: 600;
  }
  .off p {
    margin-top: 12px;
    color: var(--text-2);
    font-size: 15px;
    line-height: 1.45;
    white-space: pre-line;
  }
  .off .btn {
    min-width: 190px;
    height: 38px;
    margin-top: 22px;
  }

  .on {
    display: flex;
    flex-direction: column;
    height: 100%;
    padding: 4px 0 8px;
  }
  .label,
  .hint {
    color: var(--text-3);
    line-height: 22px;
  }
  .hint {
    font-size: 13px;
    line-height: 1.4;
  }
  .hint.amber {
    color: var(--warn);
  }
  .code {
    display: flex;
    align-items: center;
    gap: 14px;
    height: 38px;
    margin-bottom: 2px;
  }
  .code .mono {
    font-size: 16px;
    font-weight: 700;
    letter-spacing: 0.02em;
    white-space: nowrap;
  }
  .code .copy {
    width: 72px;
    height: 32px;
  }
  .gap {
    flex: 1;
  }
  .code .add {
    min-width: 132px;
    height: 32px;
  }

  .list {
    flex: 1;
    min-height: 60px;
    margin-top: 12px;
    padding: 10px 14px;
    overflow-y: auto;
  }
  .section {
    padding-top: 4px;
    color: var(--text-3);
    line-height: 26px;
    white-space: pre;
  }
  .note {
    color: var(--text-3);
    line-height: 44px;
    text-align: center;
  }
  .person {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 44px;
  }
  .dot {
    flex: none;
    width: 9px;
    height: 9px;
    margin-right: 1px;
    border-radius: 50%;
    background: var(--text-3);
    opacity: 0.6;
  }
  .dot.online {
    background: var(--ok);
    opacity: 1;
  }
  .name {
    flex: none;
    width: min(170px, 34%);
    font-weight: 600;
    text-align: left;
  }
  button.name {
    height: 32px;
    margin-left: -6px;
    padding: 0 6px;
    border: 0;
    border-radius: 5px;
    background: none;
    color: var(--text);
    cursor: pointer;
  }
  button.name:hover {
    background: rgb(255 255 255 / 0.06);
  }
  button.name.away {
    color: var(--text-2);
  }
  .detail {
    flex: 1;
    color: var(--text-3);
  }
  .act {
    flex: none;
    min-width: 104px;
  }

  .pro {
    display: flex;
    flex: none;
    align-items: center;
    gap: 12px;
    padding-top: 8px;
    color: var(--text-3);
    font-size: 12.5px;
    line-height: 1.4;
  }
  .pro span {
    flex: 1;
  }
  .pro .btn {
    flex: none;
    width: 100px;
  }
</style>
