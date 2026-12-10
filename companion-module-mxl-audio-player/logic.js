'use strict'
// Pure helpers: variables, formatting, feedback checks.
const fmt = (frames) => {
	const s = Math.max(0, Math.floor(frames / 48000))
	return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`
}

const playerChoices = (state, kind) =>
	(state?.players || []).filter((p) => !kind || p.kind === kind).map((p) => ({ id: p.id, label: p.name }))

function variableDefs(state) {
	const defs = [
		{ variableId: 'mode', name: 'Mode (edit / show)' },
		{ variableId: 'connected', name: 'Connected to the player' },
	]
	for (const p of state?.players || []) {
		defs.push(
			{ variableId: `${p.id}_state`, name: `${p.name}: state` },
			{ variableId: `${p.id}_cue`, name: `${p.name}: standby cue` },
			{ variableId: `${p.id}_cue_number`, name: `${p.name}: standby cue number` },
			{ variableId: `${p.id}_position`, name: `${p.name}: position of the first playing cue` },
			{ variableId: `${p.id}_remaining`, name: `${p.name}: remaining time of the first playing cue` },
			{ variableId: `${p.id}_timecode`, name: `${p.name}: timecode` },
		)
	}
	return defs
}

function variableValues(state, connected) {
	const v = { mode: state?.mode ?? '', connected: connected ? 'yes' : 'no' }
	for (const p of state?.players || []) {
		const a = p.active?.[0]
		v[`${p.id}_state`] = p.state
		v[`${p.id}_cue`] = p.kind === 'cartwall' ? '' : (p.cues?.[p.standby]?.name ?? '')
		v[`${p.id}_cue_number`] = p.kind === 'cartwall' ? '' : String(p.standby + 1)
		v[`${p.id}_position`] = a ? fmt(a.position) : ''
		v[`${p.id}_remaining`] = a ? fmt(a.length - a.position) : ''
		v[`${p.id}_timecode`] = p.timecode ? p.timecode.value : ''
	}
	return v
}

/** Is the pad at grid position `pad` (1-based, row by row) of bank `bank` (1-based) playing? */
function padActive(player, bank, pad) {
	return (player?.active || []).some((a) => a.pad && a.pad[0] === bank - 1 && a.pad[1] === pad - 1)
}

const cuePlaying = (player, cue) => (player?.active || []).some((a) => a.cue === cue - 1)

module.exports = { fmt, playerChoices, variableDefs, variableValues, padActive, cuePlaying }
