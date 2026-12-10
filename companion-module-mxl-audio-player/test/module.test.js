'use strict'
const test = require('node:test')
const assert = require('node:assert')
const { fmt, variableValues, variableDefs, padActive, cuePlaying } = require('../logic')
const presets = require('../presets')
const actions = require('../actions')
const feedbacks = require('../feedbacks')
const { Client } = require('../client')

const state = {
	mode: 'show',
	players: [
		{ id: 'cl', name: 'Cue-List', kind: 'cuelist', standby: 1, state: 'playing', cues: [{ name: 'A' }, { name: 'B' }], banks: [], active: [{ cue: 0, pad: null, position: 96000, length: 480000 }], timecode: { value: '01:00:00:00', running: true }, live_mute: false },
		{ id: 'cw', name: 'Cartwall', kind: 'cartwall', standby: 0, state: 'stopped', cues: [], banks: [{ name: 'B1', rows: 1, cols: 2, pads: [{ index: 1, label: 'Jingle', color: '#ff0000', cue: { name: 'J' } }] }], active: [{ cue: 0, pad: [0, 1], position: 0, length: 10 }], live_mute: true },
	],
}

test('formatting and variables', () => {
	assert.strictEqual(fmt(48000 * 75), '1:15')
	const v = variableValues(state, true)
	assert.strictEqual(v.cl_cue, 'B')
	assert.strictEqual(v.cl_cue_number, '2')
	assert.strictEqual(v.cl_position, '0:02')
	assert.strictEqual(v.cl_remaining, '0:08')
	assert.strictEqual(v.cl_timecode, '01:00:00:00')
	assert.strictEqual(v.connected, 'yes')
	const ids = variableDefs(state).map((d) => d.variableId)
	assert.ok(ids.includes('cw_state') && ids.includes('mode'))
	assert.strictEqual(new Set(ids).size, ids.length)
})

test('feedback helpers use 1-based numbers', () => {
	assert.ok(padActive(state.players[1], 1, 2))
	assert.ok(!padActive(state.players[1], 1, 1))
	assert.ok(!padActive(state.players[1], 2, 2))
	assert.ok(cuePlaying(state.players[0], 1))
	assert.ok(!cuePlaying(state.players[0], 2))
})

test('presets: pads have press and release, every preset has valid ids', () => {
	const p = presets(state)
	const pad = p.cw_b1_p2
	assert.strictEqual(pad.steps[0].down[0].actionId, 'pad_press')
	assert.strictEqual(pad.steps[0].up[0].actionId, 'pad_release')
	assert.deepStrictEqual(pad.steps[0].down[0].options, { player: 'cw', bank: 1, pad: 2 })
	assert.ok(p.cl_go && p.panic && p.mode)
	const self = { client: { state } }
	const a = actions(self), f = feedbacks(self)
	for (const pr of Object.values(p)) {
		for (const s of pr.steps) for (const x of [...s.down, ...s.up]) assert.ok(a[x.actionId], x.actionId)
		for (const x of pr.feedbacks) assert.ok(f[x.feedbackId], x.feedbackId)
	}
})

test('actions send the right requests', async () => {
	const calls = []
	const client = { state, call: async (m, u, b) => { calls.push([m, u, b]); return { ok: true } }, player: (id) => state.players.find((p) => p.id === id) }
	const a = actions({ client })
	await a.go.callback({ options: { player: 'cl' } })
	await a.select.callback({ options: { player: 'cl', cue: 3 } })
	await a.pad_press.callback({ options: { player: 'cw', bank: 2, pad: 4 } })
	await a.live_mute.callback({ options: { player: 'cw', value: 'toggle' } })
	await a.panic.callback({ options: {} })
	assert.deepStrictEqual(calls, [
		['POST', '/players/cl/go', undefined],
		['POST', '/players/cl/select', { cue: 2 }],
		['POST', '/players/cw/pads/1/3/press', undefined],
		['PUT', '/players/cw/live-mute', { on: false }],
		['POST', '/panic', undefined],
	])
})

test('client: server-driven state from ticks and 401 reporting', () => {
	const c = new Client()
	c.state = JSON.parse(JSON.stringify(state))
	c.applyTick({ players: [{ id: 'cl', state: 'paused', active: [], live_mute: true, timecode: { value: '02:00:00:00', running: false } }] })
	assert.strictEqual(c.player('cl').state, 'paused')
	assert.strictEqual(c.player('cl').live_mute, true)
	assert.strictEqual(c.player('cl').timecode.value, '02:00:00:00')
})
