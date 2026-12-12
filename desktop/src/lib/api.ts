// Typed wrappers for the Rust side's commands (src-tauri/src/lib.rs) and its one event.

import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import type { EntryKind, FriendsDo, Snapshot } from './types.ts'

/** The window as it is now. Its toasts are given once. */
export const snapshot = () => invoke<Snapshot>('snapshot')
/** A status screen's or the menu's action for the engine. */
export const engine = (command: 'SetUpPsp' | 'GiveUsbBack' | 'InstallDriver' | 'Retry' | 'NewCode') => invoke<void>('engine', { command })
export const playHere = () => invoke<void>('play_here')
export const host = (upnp: boolean) => invoke<void>('host', { upnp })
/** These three reject with what is wrong with the text, as a sentence. */
export const join = (code: string) => invoke<void>('join', { code })
export const addFriend = (code: string) => invoke<void>('add_friend', { code })
export const setName = (name: string) => invoke<void>('set_name', { name })
export const friendsDo = (action: FriendsDo) => invoke<void>('friends_do', { action })
export const acceptInvite = (id: string, join: string) => invoke<void>('accept_invite', { id, join })
export const copyCode = (which: 'join' | 'friend') => invoke<boolean>('copy_code', { which })
/** The clipboard's text if it is a code of this kind. */
export const pastedCode = (kind: EntryKind) => invoke<string | null>('pasted_code', { kind })
export const open = (what: 'status_page' | 'server_log' | 'log_folder' | 'pro_page') => invoke<void>('open', { what })

/** The engine or the friends have news: time for a new snapshot. */
export const onChanged = (fn: () => void) => listen('changed', fn)
