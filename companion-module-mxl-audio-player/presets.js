'use strict'
const { combineRgb } = require('@companion-module/base')

const hex = (s) => {
	const m = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(s || '')
	return m ? combineRgb(parseInt(m[1], 16), parseInt(m[2], 16), parseInt(m[3], 16)) : combineRgb(40, 40, 48)
}
const white = combineRgb(255, 255, 255)
const green = combineRgb(0, 140, 60)

module.exports = function presets(state) {
	const out = {}
	for (const p of state?.players || []) {
		const id = p.id
		const btn = (key, category, name, text, down, feedbacks = [], bg = combineRgb(30, 34, 42), up = []) => {
			out[`${id}_${key}`] = {
				type: 'button', category, name,
				style: { text, size: 'auto', color: white, bgcolor: bg },
				steps: [{ down, up }], feedbacks,
			}
		}
		const act = (actionId, options = {}) => ({ actionId, options: { player: id, ...options } })
		const stateFb = (s, bg) => ({ feedbackId: 'player_state', options: { player: id, state: s }, style: { bgcolor: bg, color: white } })
		if (p.kind === 'cartwall') {
			p.banks.forEach((b, bi) => {
				for (const pad of b.pads) {
					const opts = { bank: bi + 1, pad: pad.index + 1 }
					btn(`b${bi + 1}_p${pad.index + 1}`, `${p.name} · ${b.name}`, `${p.name} ${b.name}: ${pad.label}`, pad.label || pad.cue.name,
						[act('pad_press', opts)], [{ feedbackId: 'pad_active', options: { player: id, ...opts }, style: { bgcolor: green, color: white } }], hex(pad.color), [act('pad_release', opts)])
				}
			})
		} else {
			btn('go', p.name, `${p.name}: GO`, `GO\\n$(mxl-audio:${id}_cue)`, [act('go')], [stateFb('playing', green)])
			btn('next', p.name, `${p.name}: next`, 'NEXT', [act('next')])
			btn('prev', p.name, `${p.name}: previous`, 'PREV', [act('prev')])
		}
		btn('play', p.name, `${p.name}: play`, 'PLAY', [act('play')], [stateFb('playing', green)])
		btn('pause', p.name, `${p.name}: pause`, 'PAUSE', [act('pause')], [stateFb('paused', combineRgb(180, 120, 0))])
		btn('stop', p.name, `${p.name}: stop`, 'STOP', [act('stop')])
		btn('mute', p.name, `${p.name}: live mute`, 'LIVE\\nMUTE', [act('live_mute', { value: 'toggle' })], [{ feedbackId: 'live_mute', options: { player: id }, style: { bgcolor: combineRgb(190, 30, 30), color: white } }])
	}
	out.panic = {
		type: 'button', category: 'System', name: 'Panic',
		style: { text: 'PANIC', size: 'auto', color: white, bgcolor: combineRgb(160, 0, 0) },
		steps: [{ down: [{ actionId: 'panic', options: {} }], up: [] }], feedbacks: [],
	}
	out.mode = {
		type: 'button', category: 'System', name: 'Show mode',
		style: { text: 'SHOW\\n$(mxl-audio:mode)', size: 'auto', color: white, bgcolor: combineRgb(30, 34, 42) },
		steps: [{ down: [{ actionId: 'mode', options: { mode: 'show' } }], up: [] }],
		feedbacks: [{ feedbackId: 'show_mode', options: {}, style: { bgcolor: combineRgb(190, 30, 30), color: white } }],
	}
	return out
}
