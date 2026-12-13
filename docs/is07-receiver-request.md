# Request: IS-07 receivers in `mxl-nmos`

For the maintainer of the NMOS node library `mxl-nmos` (used at tag `v0.1.1`). It lists what the library would need so that aPlay can show up in the registry as an **NMOS IS-07 (Event & Tally) receiver** and be connected to a mixer's «fader open» event source with IS-05, instead of typing an address and a source id by hand.

## Why

aPlay can start and stop a player when a mixer fader opens and closes (Fader Start, `docs/api.md`, «Fader Start (NMOS IS-07)»). It is an IS-07 WebSocket client today. The address of the sender and the id of the event source are typed in by hand. With an IS-05-capable receiver, the NMOS controller of the platform would make that connection, like it does for the audio senders, and it would show up in the routing view.

## What `mxl-nmos` 0.1.1 does today (read from the source)

- Every Sender and Receiver is MXL only: `model.rs` writes `"transport": "urn:x-nmos:transport:mxl"` for both, and `node.rs` answers `/transporttype` with the same URN for every resource.
- `Format::Data` and `FlowFormat::Data` exist, but a Receiver can only be made with `Receiver::mxl(key, device_key, format, media_types)`.
- IS-05 `PATCH` accepts only the transport parameters `mxl_domain_id` and `mxl_flow_id`; every other key is refused with «'…' is not an MXL transport parameter» (`is05.rs`). A transport file is refused for receivers.
- `Activation` (the callback) carries `mxl_domain_id`, `domain_path`, `mxl_flow_id`, `master_enable`; `StagedConnection`, `ActiveConnection` and `SavedConnection` have the same two MXL fields.

## What would have to change

1. **Transport per resource.** A transport kind (`Mxl`, `WebSocket`) on Sender and Receiver. IS-04 `transport` and `/transporttype` follow it. Default stays MXL, so existing users do not change.
2. **A receiver constructor for events**, for example `Receiver::websocket_data(key, device_key, event_types)`: `format` `urn:x-nmos:format:data`, `transport` `urn:x-nmos:transport:websocket`, `caps` with the accepted event types (check the exact `caps` fields and values for data receivers against the IS-04 v1.3 schema and IS-07).
3. **IS-05 transport parameters of a WebSocket receiver**: `connection_uri` and `connection_authorization`, plus the two IS-07 extension parameters `ext_is_07_rest_api_url` and `ext_is_07_source_id`. They are needed in the staged, active and constraints documents, and the `PATCH` parser has to accept them (with `null` and `auto` handled as the schemas say). A transport file stays `null`.
4. **A generic activation.** The callback needs the resolved parameters of a WebSocket receiver (at least `connection_uri`, `ext_is_07_source_id`, `ext_is_07_rest_api_url`, `master_enable`), for example as an extra field `ws: Option<WsParams>` or a JSON object of the resolved leg. The same values have to be saved and restored (G9: `ConnectionsChanged`, `restore`).
5. **IS-04 receiver document** for such a receiver: `interface_bindings`, `subscription` with `sender_id` and `active` as it is now.
6. **Tests.** Unit tests for the parser and documents; a manual or CI run of the AMWA test suites for IS-04 and IS-05 with a data receiver. Senders (the event side) are not needed.
7. **Version.** A minor release (`0.2.0`), no change for MXL-only applications.

Everything else (registration, readiness, `bind`, `shutdown`, DNS-SD) stays as it is.

## What aPlay does afterwards

- One receiver per player that has Fader Start switched on (key `<player>/fader-start`, label «<player> Fader Start»).
- The activation callback turns `connection_uri` and `ext_is_07_source_id` into the Fader Start setting of that player and starts or stops the existing connection (`src/events.rs`). `master_enable: false` ends it.
- The dialog shows «connected by NMOS» with the sender; the manual fields stay as a fallback for setups without a controller.
- Documentation, test with a simulated sender, a deviation entry in `IMPLEMENTATION_PLAN.md` (D10 is updated).

## Open questions for the mixer team

- Does the mixer publish one boolean IS-07 event source per fader («fader open»), or a level (number)? Then the threshold in aPlay is the open level.
- Which IS-07 transport: WebSocket (what aPlay speaks) or MQTT?
- Does the mixer register its event sources and senders in the IS-04 registry (format `urn:x-nmos:format:data`, transport `urn:x-nmos:transport:websocket`)? A controller can only connect what is registered.
- Is the IS-07 connection protected (IS-10 / `connection_authorization`)?

## Alternatives

- **A (recommended):** extend `mxl-nmos` as above. One place for registration and IS-05; the mixer and other users can use it too.
- **B:** aPlay writes its own IS-04 registration and IS-05 receiver next to the library's node. Duplicates registration, versioning and the Connection API, and both would have to agree on one node and device. Not recommended.
- **C:** keep Fader Start with the address and source id typed in (works today).
