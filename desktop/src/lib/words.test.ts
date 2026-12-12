import assert from 'node:assert/strict'
import { test } from 'node:test'
import type { Banner, Menu } from './types.ts'
import { bannerWords, codePieces, entryWords, friendMenuItems, giveBackText, hostText, lockedLabel, menuItems, shortCode, shownBanners } from './words.ts'

const menu = (over: Partial<Menu> = {}): Menu => ({
  server: 'this PC',
  status_page: true,
  server_log: true,
  mode: 'local',
  hosting: null,
  set_up: false,
  give_back: false,
  restorable: [],
  driver: ['Allow USB access', false],
  ...over,
})
const labels = (m: Menu, friendsOn = false) => menuItems(m, friendsOn).map((i) => (i.separator ? '-' : `${i.checked ? '*' : ''}${i.label}${i.enabled ? '' : ' (off)'}`))

test('the menu as the Windows window has it', () => {
  assert.deepEqual(labels(menu()), [
    'Game server: this PC (off)',
    "Open the server's status page",
    "Open the server's log",
    '-',
    '*Play on this PC only',
    'Host a game for friends…',
    "Join a friend's game…",
    '-',
    'Set up PSP (off)',
    'Switch PSP-Connect off on the PSP… (off)',
    'Allow USB access (off)',
    '-',
    'Turn on friends…',
    '-',
    'Open log folder',
    'About PSP-Connect',
  ])
})

test('the menu while hosting, with friends on, on a Mac', () => {
  const m = menu({
    server: 'this PC (hosting)',
    status_page: false,
    server_log: false,
    mode: 'host',
    hosting: { has_code: false, reach: ['Friends reach this PC at 203.0.113.7:27320'], friends: 0 },
    set_up: true,
    give_back: true,
    driver: null,
  })
  assert.deepEqual(labels(m, true), [
    'Game server: this PC (hosting) (off)',
    '-',
    'Play on this PC only',
    '*Host a game for friends…',
    "Join a friend's game…",
    'Copy the join code (off)',
    'Make a new join code…',
    'Friends reach this PC at 203.0.113.7:27320 (off)',
    '-',
    'Set up PSP',
    'Switch PSP-Connect off on the PSP…',
    '-',
    'Change your name for friends…',
    'Turn friends off',
    'Remove your friend code…',
    '-',
    'Open log folder',
    'About PSP-Connect',
  ])
  // A game server named on the command line: none of the three ways to play is chosen.
  assert.ok(!labels(menu({ mode: 'remote' })).some((l) => l.startsWith('*')))
})

test("a friend's own menu", () => {
  const items = friendMenuItems('PSPF-HA4E7-QBM17…', 'Sam')
  assert.deepEqual(items[0], { label: 'PSPF-HA4E7-QBM17…', enabled: false })
  assert.deepEqual(items[1], { id: 'remove_friend', label: 'Remove Sam from friends…', enabled: true })
})

test('the boxes', () => {
  assert.equal(entryWords('Join', false, 24).button, 'Join')
  assert.equal(entryWords('Friend', false, 24).cue, 'PSPF-...')
  assert.equal(entryWords('Name', false, 24).button, 'Turn on')
  assert.equal(entryWords('Name', true, 24).button, 'Save')
  assert.equal(entryWords('Name', true, 24).limit, 24)
  assert.match(entryWords('Name', true, 24).body, /At most 24 characters\.$/)
  assert.ok(entryWords('Join', true, 24).upper && !entryWords('Name', true, 24).upper)
})

test('the dialogs', () => {
  assert.match(hostText(27320), /on UDP port 27320\. /)
  assert.match(giveBackText([]), /^PSP-Connect's plugin will be switched off in PLUGINS\.TXT, so its games stay off the USB port\.\n\nTo use/)
  assert.match(giveBackText(['psp-projector.prx', 'usbhostfs.prx']), /, and psp-projector\.prx, usbhostfs\.prx switched back on, as it was/)
  assert.match(giveBackText([]), /\n\nSwitch it off\?$/)
  assert.equal(lockedLabel('Invite', true), 'Invite  ·  Pro')
  assert.equal(lockedLabel('Invite', false), 'Invite')
})

test('banners', () => {
  const invite: Banner = { Invite: { id: 'i1', join: 'PSPC-AAAAA', text: 'Sam invites you to their game' } }
  const ask = (can_invite: boolean): Banner => ({ Ask: { from: 'PSPF-BBBBB', text: 'Kai asks to join your game', can_invite } })
  assert.deepEqual(bannerWords(invite), { text: 'Sam invites you to their game', yes: 'Join', no: 'Not now' })
  assert.equal(bannerWords(ask(true)).yes, 'Invite')
  assert.equal(bannerWords(ask(false)).yes, 'Copy code')
  assert.deepEqual(shownBanners([]), [])
  assert.deepEqual(shownBanners([invite, ask(true)]).map((b) => b.more), ['', ''])
  const many = shownBanners([invite, ask(true), ask(false), invite])
  assert.equal(many.length, 2)
  assert.deepEqual(many.map((b) => b.more), ['', '(and 2 more)'])
})

test('a join code breaks between its groups', () => {
  assert.deepEqual(codePieces('PSPC-041WP-03H0W-WG1G'), ['PSPC-', '041WP-', '03H0W-', 'WG1G'])
  assert.equal(codePieces('PSPC-041WP-03H0W-WG1G').join(''), 'PSPC-041WP-03H0W-WG1G')
  assert.deepEqual(codePieces(''), [])
  assert.equal(shortCode('PSPF-HA4E7-QBM17-0V3X9-AAAAA'), 'PSPF-HA4E7-QBM17\u2026')
})
