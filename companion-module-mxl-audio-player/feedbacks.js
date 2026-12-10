'use strict'
const { combineRgb } = require('@companion-module/base')
const { playerChoices, padActive, cuePlaying } = require('./logic')

module.exports = function feedbacks(self) {
	const c = self.client
	const green = { bgcolor: combineRgb(0, 140, 60), color: combineRgb(255, 255, 255) }
	const red = { bgcolor: combineRgb(190, 30, 30), color: combineRgb(255, 255, 255) }
	const player = (kind) => {
		const ch = playerChoices(c.state, kind)
		return { id: 'player', type: 'dropdown', label: 'Player', choices: ch, default: ch[0]?.id ?? '', allowCustom: true }
	}
	const num = (id, label) => ({ id, type: 'number', label, default: 1, min: 1, max: 9999 })
	return {
		player_state: {
			type: 'boolean', name: 'Player state', description: 'Active while the player is in the chosen state', defaultStyle: green,
			options: [player(), { id: 'state', type: 'dropdown', label: 'State', choices: [{ id: 'playing', label: 'Playing' }, { id: 'paused', label: 'Paused' }, { id: 'stopped', label: 'Stopped' }], default: 'playing' }],
			callback: (f) => c.player(f.options.player)?.state === f.options.state,
		},
		cue_standby: {
			type: 'boolean', name: 'Cue is standby', defaultStyle: { bgcolor: combineRgb(180, 120, 0), color: combineRgb(255, 255, 255) },
			options: [player('cuelist'), num('cue', 'Cue number (from 1)')],
			callback: (f) => c.player(f.options.player)?.standby === Number(f.options.cue) - 1,
		},
		cue_playing: {
			type: 'boolean', name: 'Cue is playing', defaultStyle: green,
			options: [player('cuelist'), num('cue', 'Cue number (from 1)')],
			callback: (f) => cuePlaying(c.player(f.options.player), Number(f.options.cue)),
		},
		pad_active: {
			type: 'boolean', name: 'Pad is playing', defaultStyle: green,
			options: [player('cartwall'), num('bank', 'Bank (from 1)'), num('pad', 'Pad position (from 1)')],
			callback: (f) => padActive(c.player(f.options.player), Number(f.options.bank), Number(f.options.pad)),
		},
		live_mute: {
			type: 'boolean', name: 'Live mute is on', defaultStyle: red,
			options: [player()],
			callback: (f) => !!c.player(f.options.player)?.live_mute,
		},
		show_mode: {
			type: 'boolean', name: 'Show mode is active', defaultStyle: red,
			options: [],
			callback: () => c.state?.mode === 'show',
		},
	}
}
