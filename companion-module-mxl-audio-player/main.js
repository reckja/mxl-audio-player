'use strict'
const { InstanceBase, InstanceStatus, Regex, runEntrypoint } = require('@companion-module/base')
const { Client } = require('./client')
const { variableDefs, variableValues } = require('./logic')
const getActions = require('./actions')
const getFeedbacks = require('./feedbacks')
const getPresets = require('./presets')

class MxlAudioPlayerInstance extends InstanceBase {
	constructor(internal) {
		super(internal)
		this.client = new Client()
		this.layoutKey = ''
	}

	async init(config) {
		this.client.on('connection', (ok, detail) => {
			this.updateStatus(ok ? InstanceStatus.Ok : InstanceStatus.ConnectionFailure, ok ? null : detail || 'Not connected')
			this.setVariableValues({ connected: ok ? 'yes' : 'no' })
		})
		this.client.on('state', () => this.onState())
		this.client.on('tick', () => { this.setVariableValues(variableValues(this.client.state, this.client.connected)); this.checkAllFeedbacks() })
		this.client.on('command-error', (status, error, what) => {
			this.log(status === 401 ? 'error' : 'warn', `${what}: ${status} ${error}`)
			if (status === 401) this.updateStatus(InstanceStatus.AuthenticationFailure, 'API token missing or wrong')
		})
		await this.configUpdated(config)
	}

	async configUpdated(config) {
		this.config = config
		this.updateStatus(InstanceStatus.Connecting)
		this.layoutKey = ''
		this.setActionDefinitions(getActions(this))
		this.setFeedbackDefinitions(getFeedbacks(this))
		this.client.start({ host: config.host || '127.0.0.1', port: config.port || 8200, tls: !!config.tls, token: config.token || '' })
	}

	/** The state changed: rebuild definitions and presets only when the layout (players, banks, pads, cues) changed. */
	onState() {
		const s = this.client.state
		const key = JSON.stringify((s?.players || []).map((p) => [p.id, p.name, p.kind, (p.cues || []).length, (p.banks || []).map((b) => [b.name, b.pads.map((d) => [d.index, d.label, d.color])])]))
		if (key !== this.layoutKey) {
			this.layoutKey = key
			this.setVariableDefinitions(variableDefs(s))
			this.setActionDefinitions(getActions(this))
			this.setFeedbackDefinitions(getFeedbacks(this))
			this.setPresetDefinitions(getPresets(s))
		}
		this.setVariableValues(variableValues(s, this.client.connected))
		this.checkAllFeedbacks()
	}

	getConfigFields() {
		return [
			{ type: 'textinput', id: 'host', label: 'Host', width: 8, default: '127.0.0.1', regex: Regex.SOMETHING },
			{ type: 'number', id: 'port', label: 'Port', width: 4, default: 8200, min: 1, max: 65535 },
			{ type: 'checkbox', id: 'tls', label: 'HTTPS / WSS', width: 4, default: false },
			{ type: 'secret-text', id: 'token', label: 'API token (only if the player runs with API_TOKEN)', width: 12, default: '' },
		]
	}

	async destroy() {
		this.client.stop()
	}
}

module.exports = MxlAudioPlayerInstance
runEntrypoint(MxlAudioPlayerInstance, [])
