// What the window asks and says besides the status texts (those come from the library): the
// boxes, the dialogs and the menu, worded as in the Windows window (pc/app/src/bin/window).

import type { Banner, EntryKind, Menu, Snapshot } from './types.ts'

export interface EntryWords {
  title: string
  body: string
  /** Shown in the empty box. */
  cue: string
  /** Codes are written in capitals. */
  upper: boolean
  limit: number
  button: string
}

export function entryWords(kind: EntryKind, friendsOn: boolean, nameMax: number): EntryWords {
  switch (kind) {
    case 'Join':
      return {
        title: "Join a friend's game",
        body: 'Paste the join code your friend sent you.',
        cue: 'PSPC-...',
        upper: true,
        limit: 120,
        button: 'Join',
      }
    case 'Friend':
      return {
        title: 'Add a friend',
        body: "Paste your friend's friend code: they copy it on the Friends page of their PSP-Connect. Friends add each other, so send them yours too.",
        cue: 'PSPF-...',
        upper: true,
        limit: 120,
        button: 'Add',
      }
    case 'Name':
      return {
        title: 'Your name for friends',
        body: `The name your friends see, next to the game your PSP plays. At most ${nameMax} characters.`,
        cue: 'Your name',
        upper: false,
        limit: nameMax,
        button: friendsOn ? 'Save' : 'Turn on',
      }
  }
}

export const hostText = (port: number) =>
  'Friends join your game over the internet with a join code that PSP-Connect shows here.\n\n' +
  `For that, your router has to let them in on UDP port ${port}. PSP-Connect can ask the router to open it (UPnP); it closes it again when you stop hosting.\n\n` +
  'Ask the router to open the port?\n\n' +
  '(Choose No if you have forwarded the port yourself, or do not want the router changed.)'

export const STOP_HOSTING = 'Friends are in your game: they are disconnected if you stop hosting.\n\nStop hosting?'
export const JOIN_ANOTHER = 'Friends are in your game: they are disconnected if you join another one.\n\nJoin anyway?'
export const NEW_CODE =
  'Make a new join code? The current code stops working, and friends who joined with it are disconnected (they can join again with the new code).'
export const FORGET =
  "Remove your friend code? Raven Suite's friends service forgets this PC: your friends, your friend requests and your invites go, and your friends no longer see you.\n\n" +
  'Switching friends on again gives this PC a new friend code.'

/** Before PSP-Connect's plugin is switched off; `restorable`: the plugins that come back on. */
export function giveBackText(restorable: string[]): string {
  const names = restorable.join(', ')
  const first = names
    ? `PSP-Connect's plugin will be switched off in PLUGINS.TXT, and ${names} switched back on, as it was before PSP-Connect set up this PSP.`
    : "PSP-Connect's plugin will be switched off in PLUGINS.TXT, so its games stay off the USB port."
  return `${first}\n\nTo use PSP-Connect again, choose Set up PSP.\n\nSwitch it off?`
}

export const removeFriendText = (name: string) =>
  `Remove ${name} from your friends? They stop seeing you online and can no longer be invited. To be friends again, you both add each other again.`
export const cancelRequestText = (name: string) => `Take ${name} off your list? They can still add you.`

export const aboutProText = (note: string) =>
  `${note}\n\nRaven Suite Pro is switched on in the Raven Suite hub, which shows the way to get it. Open Raven Suite's Pro page?`

export const aboutText = (version: string) =>
  `PSP-Connect ${version}\n\n` +
  "PSP ad hoc multiplayer over the internet. The PSP talks to this PC through the USB cable, and PSP-Connect takes its games' ad hoc play to an aemu game server.\n\n" +
  'Needs a PSP with the ARK-4 custom firmware.\n\n' +
  'PSP-Connect is free software under the GNU GPL, version 3 or later. It includes aemu (its ad hoc modules and the aemu_postoffice server) by Kethen and contributors.'

/** The start of a friend code, enough to tell codes apart on screen (the library's `short_code`). */
export const shortCode = (code: string) => [...code].slice(0, 16).join('') + '\u2026'

/** A button's label; one that needs Raven Suite Pro this PC does not have says so. */
export const lockedLabel = (label: string, locked: boolean) => (locked ? `${label}  ·  Pro` : label)

// ---- the menu ----------------------------------------------------------------------------------

export type MenuId =
  | 'status_page'
  | 'server_log'
  | 'local'
  | 'host'
  | 'join'
  | 'copy_code'
  | 'new_code'
  | 'set_up'
  | 'give_back'
  | 'driver'
  | 'friends_name'
  | 'friends_off'
  | 'friends_forget'
  | 'logs'
  | 'about'
  | 'remove_friend'

export type MenuItem =
  | { separator: true }
  | { separator?: false; label: string; id?: MenuId; enabled: boolean; checked?: boolean }

const line = (label: string): MenuItem => ({ label, enabled: false })
const item = (id: MenuId, label: string, enabled = true): MenuItem => ({ id, label, enabled })
const check = (id: MenuId, label: string, checked: boolean): MenuItem => ({ id, label, enabled: true, checked })
const separator: MenuItem = { separator: true }

/** The menu at the top right, and on a right-click. */
export function menuItems(menu: Menu, friendsOn: boolean): MenuItem[] {
  const items: MenuItem[] = [line(`Game server: ${menu.server}`)]
  if (menu.status_page) items.push(item('status_page', "Open the server's status page"))
  if (menu.server_log) items.push(item('server_log', "Open the server's log"))
  items.push(
    separator,
    check('local', 'Play on this PC only', menu.mode === 'local'),
    check('host', 'Host a game for friends…', menu.mode === 'host'),
    check('join', "Join a friend's game…", menu.mode === 'join'),
  )
  if (menu.hosting) {
    items.push(item('copy_code', 'Copy the join code', menu.hosting.has_code), item('new_code', 'Make a new join code…'))
    items.push(...menu.hosting.reach.map(line))
  }
  items.push(separator, item('set_up', 'Set up PSP', menu.set_up), item('give_back', 'Switch PSP-Connect off on the PSP…', menu.give_back))
  if (menu.driver) items.push(item('driver', menu.driver[0], menu.driver[1]))
  items.push(separator)
  if (friendsOn) {
    items.push(
      item('friends_name', 'Change your name for friends…'),
      item('friends_off', 'Turn friends off'),
      item('friends_forget', 'Remove your friend code…'),
    )
  } else {
    items.push(item('friends_name', 'Turn on friends…'))
  }
  items.push(separator, item('logs', 'Open log folder'), item('about', 'About PSP-Connect'))
  return items
}

/** The small menu under a friend's name: their code, and the way to remove them. */
export const friendMenuItems = (shortCode: string, name: string): MenuItem[] => [
  line(shortCode),
  item('remove_friend', `Remove ${name} from friends…`),
]

// ---- banners and codes -------------------------------------------------------------------------

/** A banner's text and its two buttons. */
export function bannerWords(banner: Banner): { text: string; yes: string; no: string } {
  if ('Invite' in banner) return { text: banner.Invite.text, yes: 'Join', no: 'Not now' }
  return { text: banner.Ask.text, yes: banner.Ask.can_invite ? 'Invite' : 'Copy code', no: 'Not now' }
}

/** The banners there is room for, and what the last of them says of the rest. */
export function shownBanners(banners: Banner[]): { banner: Banner; more: string }[] {
  return banners.slice(0, 2).map((banner, i) => ({ banner, more: i === 1 && banners.length > 2 ? `(and ${banners.length - 2} more)` : '' }))
}

/** A join code in the pieces it may be broken between when it does not fit on a line. */
export const codePieces = (code: string): string[] => code.match(/[^-]+-?/g) ?? []

/** The footer the window shows: on the Friends page the join code goes with each invite. */
export const footerFor = (s: Snapshot, friendsPage: boolean) => (friendsPage ? s.friends_footer : s.footer)
