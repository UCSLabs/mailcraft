# A TLS bridge for a server that offers only CBC cipher suites

For a mail server whose TLS offers nothing MailCraft speaks (#977). MailCraft is built on rustls,
which implements no CBC suite — [deliberately](https://github.com/rustls/rustls/blob/main/rustls/src/manual/tlsvulns.rs) —
so such a server cannot be reached at all: no IMAP, no SMTP, no Exchange Web Services. What one
offers, and what it reads as, is in [`docs/exchange-servers.md`](../../docs/exchange-servers.md#servers-whose-tls-offers-only-cbc-cipher-suites-977).

**Turning the AES-GCM suites on at the server is the cure.** This is what to do while an
administrator can't: a bridge on the same computer that speaks AES-GCM to MailCraft and CBC to the
server. Both legs are encrypted; the bytes pass through the bridge's memory, as they pass through
MailCraft's.

```
MailCraft ──TLS (AES-GCM)──► 127.0.0.1:8443 ──TLS (CBC)──► mail.example.org:443
```

## What it needs

`python3` (3.8 or later) and `openssl` on the `PATH`. Nothing else, and nothing to install.

## Once

```sh
./mailcraft-legacy-tls-bridge.py --init
```

That makes `bridge.crt` and `bridge.key` here (the key is readable by its owner alone) and prints
the certificate's SHA-256 fingerprint, which it also keeps in `bridge.fingerprint`.

## Every time, or as a service

```sh
./mailcraft-legacy-tls-bridge.py --upstream mail.example.org --verbose
```

and in MailCraft, the account's **Server address (Exchange Web Services)** becomes
`https://127.0.0.1:8443/EWS/Exchange.asmx`, with the fingerprint trusted — the window asks about
the certificate it doesn't know, and takes that fingerprint there.

As a user service, so that it is there whenever the window is:

```ini
# ~/.config/systemd/user/mailcraft-legacy-tls-bridge.service
[Unit]
Description=TLS bridge for a mail server that offers only CBC suites
After=network-online.target
Wants=network-online.target

[Service]
ExecStart=%h/contrib/legacy-tls-bridge/mailcraft-legacy-tls-bridge.py --upstream mail.example.org
Restart=always
RestartSec=3

[Install]
WantedBy=default.target
```

```sh
systemctl --user daemon-reload && systemctl --user enable --now mailcraft-legacy-tls-bridge
journalctl --user -u mailcraft-legacy-tls-bridge -f
```

## What to know

- **The bridge must be running** for Send/Receive of that account to work. Without it the account
  reports that the server can't be reached.
- **The certificate is the bridge's own**, not the server's, so MailCraft checks nothing about the
  server's certificate on the way: the bridge checks it, with the system's authorities, and refuses
  a server whose certificate doesn't hold. Regenerating the bridge's certificate means trusting the
  new fingerprint in the account again.
- **Only loopback.** It listens on `127.0.0.1` and nothing else; the port is open to any program on
  this computer, as MailCraft's own control channel is.
- **IMAP and SMTP are not covered by the fingerprint.** Their accounts have no certificate to trust
  by fingerprint, so a bridge for them needs a certificate the system trusts, or an unencrypted leg
  over loopback (`security: none` in the account, to `127.0.0.1`) with TLS only on the far side.
  Exchange Web Services has the fingerprint, so it is the path this script is written for.
- **It is a workaround**, and its whole reason disappears the day the server offers
  `TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384` or TLS 1.3.
