'use strict'
// Connection to the player: state over REST, live updates over WebSocket, commands over REST.
// Server-driven: the local state changes only when the server reports it.
const EventEmitter = require('node:events')

class Client extends EventEmitter {
	constructor() {
		super()
		this.cfg = null
		this.state = null // snapshot from /state: {mode, outputs, players}
		this.connected = false
		this.ws = null
		this.timer = null
		this.backoff = 500
		this.closed = false
		this.lastMsg = 0
		this.watchdog = null
	}

	base(scheme = 'http') {
		const c = this.cfg
		const tls = c.tls ? 's' : ''
		return `${scheme}${tls}://${c.host}:${c.port}/api/v1`
	}

	start(cfg) {
		this.stop()
		this.cfg = cfg
		this.closed = false
		this.backoff = 500
		this.watchdog = setInterval(() => {
			if (this.ws && this.ws.readyState === 1 && Date.now() - this.lastMsg > 3000) this.ws.close()
		}, 1000)
		this.connect()
	}

	stop() {
		this.closed = true
		clearTimeout(this.timer)
		clearInterval(this.watchdog)
		if (this.ws) {
			this.ws.onclose = null
			try { this.ws.close() } catch { /* ignore */ }
			this.ws = null
		}
		this.setConnected(false)
	}

	setConnected(v, detail) {
		if (this.connected !== v || detail) {
			this.connected = v
			this.emit('connection', v, detail)
		}
	}

	retry() {
		if (this.closed) return
		clearTimeout(this.timer)
		this.timer = setTimeout(() => this.connect(), this.backoff)
		this.backoff = Math.min(this.backoff * 1.6, 5000)
	}

	connect() {
		if (this.closed) return
		let ws
		try {
			ws = new WebSocket(`${this.base('ws')}/ws`)
		} catch (e) {
			this.setConnected(false, String(e))
			return this.retry()
		}
		this.ws = ws
		ws.onopen = () => {
			this.backoff = 500
			this.lastMsg = Date.now()
			this.refresh().then(() => this.setConnected(true))
		}
		ws.onmessage = (ev) => {
			this.lastMsg = Date.now()
			let m
			try { m = JSON.parse(ev.data) } catch { return }
			if (m.type === 'state') {
				this.state = m.state
				this.emit('state')
			} else if (m.type === 'tick' && this.state) {
				this.applyTick(m)
				this.emit('tick')
			}
		}
		ws.onerror = () => { try { ws.close() } catch { /* ignore */ } }
		ws.onclose = () => {
			this.ws = null
			this.setConnected(false)
			this.retry()
		}
	}

	applyTick(m) {
		for (const t of m.players || []) {
			const p = this.state.players.find((x) => x.id === t.id)
			if (!p) continue
			p.state = t.state
			p.active = t.active
			if (typeof t.live_mute === 'boolean') p.live_mute = t.live_mute
			if (t.timecode && p.timecode) Object.assign(p.timecode, t.timecode)
		}
	}

	async refresh() {
		try {
			const r = await fetch(`${this.base()}/state`)
			if (r.ok) {
				this.state = await r.json()
				this.emit('state')
			}
		} catch { /* the WebSocket reconnect handles it */ }
	}

	/** Send a command; resolves {ok, status, error}. */
	async call(method, path, body) {
		const headers = {}
		if (this.cfg.token) headers.Authorization = `Bearer ${this.cfg.token}`
		if (body !== undefined) headers['Content-Type'] = 'application/json'
		try {
			const r = await fetch(`${this.base()}${path}`, {
				method,
				headers,
				body: body === undefined ? undefined : JSON.stringify(body),
			})
			if (r.ok) return { ok: true, status: r.status }
			let error = r.statusText
			try { error = (await r.json()).error || error } catch { /* no body */ }
			this.emit('command-error', r.status, error, `${method} ${path}`)
			return { ok: false, status: r.status, error }
		} catch (e) {
			this.emit('command-error', 0, String(e), `${method} ${path}`)
			return { ok: false, status: 0, error: String(e) }
		}
	}

	player(id) {
		return this.state?.players.find((p) => p.id === id)
	}
}

module.exports = { Client }
