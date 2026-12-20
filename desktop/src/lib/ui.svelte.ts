// The window's state and what its buttons do. The Rust side holds the engine and the friends;
// here is only what is open in the window (the Friends page, a box, the menu, a dialog, the
// toast), as in the Windows window (pc/app/src/bin/window/ui.rs).

import * as api from './api.ts'
import type { Action, Banner, EntryKind, FriendButton, Person, Snapshot } from './types.ts'
import {
  aboutProText,
  aboutText,
  cancelRequestText,
  FORGET,
  friendMenuItems,
  giveBackText,
  hostText,
  JOIN_ANOTHER,
  menuItems,
  NEW_CODE,
  removeFriendText,
  STOP_HOSTING,
  type MenuId,
  type MenuItem,
} from './words.ts'

export interface Entry {
  kind: EntryKind
  text: string
  error: string | null
}

export interface OpenMenu {
  items: MenuItem[]
  /** Where it opens, in the window: its top left corner, or its top right one. */
  x: number
  y: number
  from: 'left' | 'right'
  pick: (id: MenuId) => void
}

export interface Choice {
  label: string
  value: unknown
  primary?: boolean
}
export interface Dialog {
  title: string
  text: string
  choices: Choice[]
  /** The answer when it is closed with Esc. */
  closed: unknown
  resolve: (value: unknown) => void
}

export const ui: {
  snap: Snapshot | null
  /** The Friends page is open. */
  page: boolean
  entry: Entry | null
  menu: OpenMenu | null
  dialog: Dialog | null
  toast: string | null
} = $state({ snap: null, page: false, entry: null, menu: null, dialog: null, toast: null })

// ---- toasts --------------------------------------------------------------------------------------

/** How long a toast stays. */
const TOAST_MS = 2600
const queue: string[] = []
let toastTimer: ReturnType<typeof setTimeout> | undefined
/** A demo's own toast stays up until another one comes. */
let staying = false

function nextToast() {
  clearTimeout(toastTimer)
  staying = false
  ui.toast = queue.shift() ?? null
  if (ui.toast !== null) toastTimer = setTimeout(nextToast, TOAST_MS)
}

/** Shows `text` after the toasts that wait. */
export function toast(text: string) {
  queue.push(text)
  if (ui.toast === null || staying) nextToast()
}

/** Shows `text` now. */
export function toastNow(text: string) {
  queue.unshift(text)
  nextToast()
}

// ---- dialogs -------------------------------------------------------------------------------------

/** Asks with a dialog; resolves with the chosen value, or `closed` when it is closed. */
export function ask<T>(title: string, text: string, choices: { label: string; value: T; primary?: boolean }[], closed: T): Promise<T> {
  ui.dialog?.resolve(ui.dialog.closed)
  return new Promise<T>((resolve) => {
    ui.dialog = { title, text, choices, closed, resolve: resolve as (value: unknown) => void }
  })
}

export function answer(value: unknown) {
  const d = ui.dialog
  ui.dialog = null
  d?.resolve(value)
}

const yesNo = (title: string, text: string) =>
  ask(title, text, [{ label: 'Yes', value: true, primary: true }, { label: 'No', value: false }], false)

/** For what needs a second thought, such as listing a room: No is the button to press. */
const yesNoCareful = (title: string, text: string) =>
  ask(title, text, [{ label: 'Yes', value: true }, { label: 'No', value: false, primary: true }], false)

// ---- the snapshot ----------------------------------------------------------------------------------

let refreshing = false
let again = false

/** Takes the window's state from the Rust side. Asked for again while one is under way, it runs once more after. */
export async function refresh() {
  if (refreshing) {
    again = true
    return
  }
  refreshing = true
  try {
    do {
      again = false
      const first = ui.snap === null
      const s = await api.snapshot()
      ui.snap = s
      for (const t of s.toasts) toast(t)
      if (first && s.demo) {
        ui.page = s.demo.friends_page
        if (s.demo.entry) void openEntry(s.demo.entry)
        if (s.demo.toast !== null) {
          ui.toast = s.demo.toast
          staying = true
        }
      }
    } while (again)
  } catch (e) {
    console.error(e)
  } finally {
    refreshing = false
  }
}

/** Runs a command of the Rust side, then shows what it changed. */
async function run(command: Promise<void>) {
  try {
    await command
  } catch (e) {
    toastNow(typeof e === 'string' ? e : String(e))
  }
  await refresh()
}

/** Starts the window: the first snapshot, and a new one whenever there is news or time has passed. */
export async function start() {
  await api.onChanged(() => void refresh())
  await refresh()
  // The minutes in the bar and "3 hours ago" on the Friends page move on by themselves.
  setInterval(() => void refresh(), 10_000)
}

// ---- boxes -----------------------------------------------------------------------------------------

export async function openEntry(kind: EntryKind) {
  if (ui.entry) return
  ui.entry = { kind, text: '', error: null }
  // (the box as the state holds it, which is not the object just given to it)
  const entry = ui.entry
  ui.menu = null
  // A code that was just copied is already in the box; the name is the one in use.
  const text = kind === 'Name' ? (ui.snap?.friends.name ?? '') : ((await api.pastedCode(kind).catch(() => null)) ?? '')
  if (ui.entry === entry && ui.entry.text === '') ui.entry.text = text
}

export function closeEntry() {
  ui.entry = null
}

export async function submitEntry() {
  const entry = ui.entry
  if (!entry) return
  try {
    if (entry.kind === 'Join') await api.join(entry.text)
    else if (entry.kind === 'Friend') await api.addFriend(entry.text)
    else await api.setName(entry.text)
  } catch (e) {
    entry.error = typeof e === 'string' ? e : String(e)
    return
  }
  if (ui.entry === entry) ui.entry = null
  if (entry.kind === 'Name') ui.page = true
  await refresh()
}

// ---- actions ---------------------------------------------------------------------------------------

/** A status screen's button. */
export function runCard(action: Action) {
  if (action === 'EnterCode') void openEntry('Join')
  else void run(api.engine(action))
}

export function toggleFriends() {
  closeEntry()
  ui.page = !ui.page
}

/** Puts `text` on the clipboard with the web view's own copy. It needs a click behind it. */
function webCopy(text: string): boolean {
  const area = document.createElement('textarea')
  area.value = text
  area.readOnly = true
  area.style.cssText = 'position:fixed;left:-9999px;top:0;opacity:0'
  document.body.append(area)
  area.select()
  let ok = false
  try {
    ok = document.execCommand('copy')
  } catch {
    ok = false
  }
  area.remove()
  return ok
}

/** Copies this PC's join code or friend code, with a toast. */
export async function copyCode(which: 'join' | 'friend') {
  const text = which === 'join' ? ui.snap?.join_code : ui.snap?.friend_code
  if (!text) return
  const ok = webCopy(text) || (await api.copyCode(which).catch(() => false))
  if (which === 'join') toastNow(ok ? 'Join code copied' : 'Could not copy the join code')
  else if (ok) toastNow('Friend code copied')
}

async function startHosting() {
  const upnp = await ask<boolean | null>(
    'Host a game',
    hostText(ui.snap?.host_port ?? 0),
    [
      { label: 'Yes', value: true, primary: true },
      { label: 'No', value: false },
      { label: 'Cancel', value: null },
    ],
    null,
  )
  if (upnp !== null) await run(api.host(upnp))
}

/** Play on this PC only, after asking if friends would be dropped. */
async function playHere() {
  if ((ui.snap?.menu.hosting?.friends ?? 0) > 0 && !(await yesNo('PSP-Connect', STOP_HOSTING))) return
  await run(api.playHere())
}

/** What Raven Suite Pro adds, and the way to its page. */
export async function aboutPro() {
  if (await yesNo('Raven Suite Pro', aboutProText(ui.snap?.pro_note ?? '', ui.snap?.pro_how ?? ''))) await run(api.open('pro_page'))
}

async function picked(id: MenuId) {
  const s = ui.snap
  if (!s) return
  switch (id) {
    case 'status_page':
    case 'server_log':
      return run(api.open(id))
    case 'logs':
      return run(api.open('log_folder'))
    case 'local':
      return s.menu.mode === 'local' ? undefined : playHere()
    case 'host':
      return s.menu.mode === 'host' ? undefined : startHosting()
    case 'join':
      return openEntry('Join')
    case 'copy_code':
      return copyCode('join')
    case 'new_code':
      return (await yesNo('PSP-Connect', NEW_CODE)) ? run(api.engine('NewCode')) : undefined
    case 'set_up':
      return run(api.engine('SetUpPsp'))
    case 'give_back':
      return (await yesNo('PSP-Connect', giveBackText(s.menu.restorable))) ? run(api.engine('GiveUsbBack')) : undefined
    case 'driver':
      return run(api.engine('InstallDriver'))
    case 'friends_name':
      ui.page = true
      return openEntry('Name')
    case 'friends_off':
      return run(api.friendsDo({ what: 'TurnOff' }))
    case 'friends_forget':
      return (await yesNo('Friends', FORGET)) ? run(api.friendsDo({ what: 'Forget' })) : undefined
    case 'about':
      await ask('About PSP-Connect', aboutText(s.version, s.licence), [{ label: 'OK', value: true, primary: true }], true)
      return
    case 'remove_friend':
      return
  }
}

/** Opens the menu with its top left corner at (x, y), or its top right one. */
export function openMenu(x: number, y: number, from: 'left' | 'right' = 'left') {
  const s = ui.snap
  if (!s || ui.dialog) return
  ui.menu = { items: menuItems(s.menu, s.friends.on), x, y, from, pick: (id) => void picked(id) }
}

// ---- friends ---------------------------------------------------------------------------------------

/** A button on a friend's row. */
export async function friendButton(person: Person, button: FriendButton) {
  if (button.locked) return aboutPro()
  if (button.ask && !(await yesNoCareful('PSP-Connect', button.ask))) return
  switch (button.act) {
    case 'Invite':
      return run(api.friendsDo({ what: 'Invite', code: person.code }))
    case 'Ask':
      return run(api.friendsDo({ what: 'Ask', code: person.code }))
    case 'List':
    case 'Unlist':
    case 'Lock':
    case 'Unlock':
      return run(api.friendsDo({ what: button.act }))
    case 'Remove':
      return run(api.friendsDo({ what: 'RemovePlayer', name: person.code }))
    case 'Join':
      if ((ui.snap?.menu.hosting?.friends ?? 0) > 0 && !(await yesNo('PSP-Connect', JOIN_ANOTHER))) return
      ui.page = false
      return run(api.friendsDo({ what: 'Join', code: person.code }))
    case 'Cancel':
      if (await yesNo('Friends', cancelRequestText(person.name))) await run(api.friendsDo({ what: 'Remove', code: person.code }))
  }
}

/** A friend's name: a small menu with their code and the way to remove them. */
export function friendMenu(person: Person, shortCode: string, x: number, y: number) {
  ui.menu = {
    items: friendMenuItems(shortCode, person.name),
    x,
    y,
    from: 'left',
    pick: async (id) => {
      if (id === 'remove_friend' && (await yesNo('Friends', removeFriendText(person.name)))) {
        await run(api.friendsDo({ what: 'Remove', code: person.code }))
      }
    },
  }
}

/** A banner's first button: join the game, invite the friend who asks, or copy the code for them. */
export async function bannerYes(banner: Banner) {
  if ('Invite' in banner) {
    const { id, join } = banner.Invite
    if ((ui.snap?.menu.hosting?.friends ?? 0) > 0 && !(await yesNo('PSP-Connect', JOIN_ANOTHER))) return
    ui.page = false
    return run(api.acceptInvite(id, join))
  }
  const { from, can_invite } = banner.Ask
  if (can_invite) return run(api.friendsDo({ what: 'Invite', code: from }))
  await copyCode('join')
  await run(api.friendsDo({ what: 'DismissAsk', from }))
}

/** A banner's "Not now". */
export function bannerNo(banner: Banner) {
  void run(api.friendsDo('Invite' in banner ? { what: 'DismissInvite', id: banner.Invite.id } : { what: 'DismissAsk', from: banner.Ask.from }))
}
