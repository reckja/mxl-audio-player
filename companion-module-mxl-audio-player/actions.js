'use strict'
const { playerChoices } = require('./logic')

module.exports = function actions(self) {
	const c = self.client
	const players = (kind) => {
		const ch = playerChoices(c.state, kind)
		return { id: 'player', type: 'dropdown', label: kind === 'cartwall' ? 'Cartwall' : 'Player', choices: ch, default: ch[0]?.id ?? '', allowCustom: true, tooltip: 'Player id (custom values allowed)' }
	}
	const num = (id, label, min = 1, max = 9999) => ({ id, type: 'number', label, default: 1, min, max, useVariables: false })
	const on = (opts) => encodeURIComponent(String(opts.player))

	const transport = (cmd) => async (e) => { await c.call('POST', `/players/${on(e.options)}/${cmd}`) }
	const defs = {
		go: { name: 'Cue list: GO', options: [players('cuelist')], callback: transport('go') },
		play: { name: 'Player: Play', options: [players()], callback: transport('play') },
		pause: { name: 'Player: Pause', options: [players()], callback: transport('pause') },
		resume: { name: 'Player: Resume', options: [players()], callback: transport('resume') },
		stop: { name: 'Player: Stop', options: [players()], callback: transport('stop') },
		next: { name: 'Cue list: next cue', options: [players('cuelist')], callback: transport('next') },
		prev: { name: 'Cue list: previous cue', options: [players('cuelist')], callback: transport('prev') },
		select: {
			name: 'Cue list: select cue',
			options: [players('cuelist'), num('cue', 'Cue number (from 1)')],
			callback: async (e) => { await c.call('POST', `/players/${on(e.options)}/select`, { cue: Number(e.options.cue) - 1 }) },
		},
		pad_press: {
			name: 'Cartwall: press pad',
			description: 'Put this on the down side of a button and "release pad" on the up side for gate and hold pads.',
			options: [players('cartwall'), num('bank', 'Bank (from 1)'), num('pad', 'Pad position in the bank (from 1, row by row)')],
			callback: async (e) => { await c.call('POST', `/players/${on(e.options)}/pads/${Number(e.options.bank) - 1}/${Number(e.options.pad) - 1}/press`) },
		},
		pad_release: {
			name: 'Cartwall: release pad',
			options: [players('cartwall'), num('bank', 'Bank (from 1)'), num('pad', 'Pad position in the bank (from 1, row by row)')],
			callback: async (e) => { await c.call('POST', `/players/${on(e.options)}/pads/${Number(e.options.bank) - 1}/${Number(e.options.pad) - 1}/release`) },
		},
		pad_trigger: {
			name: 'Cartwall: trigger pad (press and release)',
			options: [players('cartwall'), num('bank', 'Bank (from 1)'), num('pad', 'Pad position in the bank (from 1, row by row)')],
			callback: async (e) => {
				const u = `/players/${on(e.options)}/pads/${Number(e.options.bank) - 1}/${Number(e.options.pad) - 1}/`
				const r = await c.call('POST', u + 'press')
				if (r.ok) setTimeout(() => c.call('POST', u + 'release'), 60)
			},
		},
		live_mute: {
			name: 'Player: live mute',
			options: [players(), { id: 'value', type: 'dropdown', label: 'Set', choices: [{ id: 'on', label: 'On' }, { id: 'off', label: 'Off' }, { id: 'toggle', label: 'Toggle' }], default: 'toggle' }],
			callback: async (e) => {
				const p = c.player(e.options.player)
				const next = e.options.value === 'toggle' ? !p?.live_mute : e.options.value === 'on'
				await c.call('PUT', `/players/${on(e.options)}/live-mute`, { on: next })
			},
		},
		mode: {
			name: 'Mode: edit / show',
			options: [{ id: 'mode', type: 'dropdown', label: 'Mode', choices: [{ id: 'show', label: 'Show' }, { id: 'edit', label: 'Edit' }], default: 'show' }],
			callback: async (e) => { await c.call('PUT', '/mode', { mode: e.options.mode }) },
		},
		panic: { name: 'Panic: stop everything', options: [], callback: async () => { await c.call('POST', '/panic') } },
	}
	return defs
}
