// What the Rust side (src-tauri/src/shell.rs) hands the page: the window as it is now. The
// words are made in the library (pc/app/src/view.rs and friends_view.rs), for both windows.

/** What a status screen's button does. */
export type Action = 'SetUpPsp' | 'InstallDriver' | 'Retry' | 'EnterCode'

export interface Card {
  title: string
  body: string
  /** The button's label and what it does. */
  action: [string, Action] | null
}

export type Dot = 'Green' | 'Grey' | 'Amber'

export interface Panel {
  title: string
  /** At the right of the title: friends, or ping. */
  right: string
  /** The join code, with a Copy button. */
  code: string | null
  lines: string[]
  warning: string | null
}
export type Footer = { Hint: string } | { Panel: Panel }

/** Who is playing on the game server. */
export type PlayerRow = { Game: [string, string] } | { Room: [string, string] } | { Lobby: string } | { Note: string }

export interface Said {
  name: string
  text: string
  /** Written on this PSP. */
  own: boolean
}

export interface Connected {
  title: string
  body: string
  rows: PlayerRow[]
  chat: Said[]
}

export type Act = 'Invite' | 'Ask' | 'Cancel' | 'List' | 'Unlist' | 'Lock' | 'Unlock' | 'Remove' | 'Join'

export interface FriendButton {
  label: string
  act: Act
  primary: boolean
  /** Needs Raven Suite Pro, which this PC does not have. */
  locked: boolean
  /** Asked first (No the default): the button acts only on Yes. */
  ask: string | null
}

export interface Person {
  code: string
  name: string
  /** Online, offline, or no dot (not a friend yet). */
  online: boolean | null
  detail: string
  buttons: FriendButton[]
  /** A friend: the name offers to remove them. */
  friend: boolean
}
export type FriendRow = { Section: string } | { Person: Person } | { Note: string }

export interface FriendsOff {
  title: string
  body: string
  button: string
}
export interface FriendsOn {
  code: string
  name: string
  add_locked: boolean
  hint: string | null
  problem: string | null
  rows: FriendRow[]
  pro_note: string | null
}
export type FriendsPage = { Off: FriendsOff } | { On: FriendsOn }

export type Banner =
  | { Invite: { id: string; join: string; text: string } }
  | { Ask: { from: string; text: string; can_invite: boolean } }

/** A box the window asks something in. */
export type EntryKind = 'Join' | 'Friend' | 'Name'

export interface Menu {
  server: string
  status_page: boolean
  server_log: boolean
  mode: 'local' | 'host' | 'join' | 'remote'
  hosting: { has_code: boolean; reach: string[]; friends: number } | null
  set_up: boolean
  give_back: boolean
  restorable: string[]
  /** The entry that makes the PSP's USB device usable, and whether it can be chosen. */
  driver: [string, boolean] | null
}

export interface Snapshot {
  version: string
  /** A demo screen: what it starts with. */
  demo: { entry: EntryKind | null; friends_page: boolean; toast: string | null } | null
  dot: Dot
  bar: string
  card: Card | null
  notice: string | null
  connected: Connected | null
  footer: Footer
  /** The footer on the Friends page. */
  friends_footer: Footer
  friends: {
    on: boolean
    name: string
    page: FriendsPage
    short_code: string | null
    banners: Banner[]
    waiting: number
  }
  menu: Menu
  toasts: string[]
  join_code: string | null
  friend_code: string | null
  pro_note: string
  pro_how: string
  licence: string
  host_port: number
  name_max: number
}

/** What the friends buttons, the banners and the menu's friends entries ask for. */
export type FriendsDo =
  | { what: 'TurnOff' }
  | { what: 'Forget' }
  | { what: 'Invite'; code: string }
  | { what: 'Ask'; code: string }
  | { what: 'Remove'; code: string }
  | { what: 'DismissInvite'; id: string }
  | { what: 'DismissAsk'; from: string }
  | { what: 'List' }
  | { what: 'Unlist' }
  | { what: 'Lock' }
  | { what: 'Unlock' }
  | { what: 'RemovePlayer'; name: string }
  | { what: 'Join'; code: string }
