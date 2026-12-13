# tunakvm-server

Build with `cargo build -p tunakvm-server`. Use a private data directory.
Keep the fingerprint for client verification and store the join key securely.
Creation and rotation print the new key once. The admin credential stays in
`admin.token`.

```sh
tunakvm-server init --data-dir ./data --group-name home
tunakvm-server serve --data-dir ./data --bind 192.168.1.100:24880 --relay-bind 192.168.1.100:24881 --health-bind 127.0.0.1:24882
tunakvm-server status --data-dir ./data
tunakvm-server group create --data-dir ./data --name work --require-approval
tunakvm-server group list --data-dir ./data
tunakvm-server group rotate-key --data-dir ./data --group-id "$GROUP"
tunakvm-server member list --data-dir ./data --group-id "$GROUP"
tunakvm-server member approve --data-dir ./data --group-id "$GROUP" --device-id "$DEVICE"
```

Use the same flags for `reject` and `revoke`. Local commands share the locked
state file with the daemon. Local status reflects stored heartbeats and the
CLI process uptime. Query authenticated `server.health` for daemon uptime.
The optional plain HTTP GET /healthz endpoint reports liveness only.

## Client protocol

Pin SHA-256 of the DER certificate against the trusted init fingerprint
before sending credentials. Each TLS frame starts with a four-byte big-endian
JSON byte count. Requests may contain up to 65536 UTF-8 bytes. For example,
`{"id":1,"method":"server.health","params":{"admin_token":"..."}}`.
Responses echo an optional id and contain either result or error.
Send credentials on each request. The idle read timeout is 30 seconds.

* Send group.join with join_key, device_name, platform, pubkey_hex (32 bytes
  in hex), device_id (lowercase SHA-256 hex of raw public key), lan_addrs,
  and optional group_name and cert_der_b64. Keep the returned session_token.
  Rejoining an existing device also requires that token and replaces it.
  A pending token becomes usable after approval. Rotation leaves sessions intact.
* Use session_token for group.members, group.heartbeat (lan_addrs and optional
  active_path), server.health and session.coordinate (target_device_id).
  Heartbeat every five seconds. Presence expires after 15 seconds.
* Use admin_token for group.members, admin.group.list, admin.group.create
  (group_name and require_approval), admin.group.rotate_key (group_id) and
  admin.member.approve, reject, revoke or set_permissions (group_id and
  device_id). The last operation takes a permissions object with allow_input,
  allow_video, allow_audio, allow_file, allow_pen and allow_annotate.
  All default to false. Clients enforce permissions on encrypted content.

Choose a client-reachable relay bind address. Deliver the coordination result
to the other peer over an authenticated channel. Each peer sends one TCP line
`{"session_id":"...","relay_token":"...","device_id":"..."}\n` and waits for
`{"ok":true}\n`. Tickets expire after 60 seconds and the second peer has
at most 30 seconds after the first connects. The handshake exposes the bearer
ticket on the network. Use a trusted network or protected tunnel and mutually
authenticate and encrypt peer traffic end to end. Revocation blocks new
handshakes and leaves established byte streams open.
