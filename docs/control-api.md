# Control RVP from a local script

For a phone browser use the [pairing instructions](../README.md#remote-control-from-your-phone).
For a program on the same computer, open **Preferences > Remote Control**.
Under **Unified Remote and scripts on this computer**, enable
**Let remotes control RVP** and check the port. The JSON service uses
HTTP/1.1 on `127.0.0.1` only and starts disabled.

Press **Copy** beside **Token** on that page. Send the token in the
`Authorization: Bearer TOKEN` header to `http://127.0.0.1:48931` or
the port you chose. **Renew** makes a new token. Keep it private.
Send it only while RVP is running. Another local process could take
the port when RVP closes.

The bundled Unified Remote client uses
signed requests instead. A request to `GET /api/nonce` needs no token.
All other requests require authentication. The server rejects browser
Origin headers and non-loopback hosts.

| Request | Purpose |
|---|---|
| `GET /api/status` | Read playback and tracks. Use `?since=V&wait=S` to wait for a change. |
| `GET /api/actions` | List action names and labels. |
| `POST /api/action/NAME` | Run the named menu or keyboard action. |
| `POST /api/seek` | Set seconds with `to`, move by seconds with `by`, or use `fraction`. |
| `POST /api/volume` | Set `percent` or `mute`, or both. |
| `POST /api/open` | Open a file, folder or network address in `path`. |
| `POST /api/track` | Choose an `audio` or `subtitle` ID from status. Set `subtitle` to false to hide subtitles. |
| `GET /api/albums` and `GET /api/albums/A` | List albums and entries in album A. |
| `POST /api/albums/A/play/E` | Play entry E of album A. |

See the [protocol and request limits](../crates/app/src/control/mod.rs)
for the signed client and status fields.
