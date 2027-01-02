#!/usr/bin/env python3
# SPDX-FileCopyrightText: MailCraft contributors
# SPDX-License-Identifier: MIT OR Apache-2.0
"""A TLS bridge for a mail server that offers only CBC cipher suites (#977).

MailCraft is built on rustls, which implements no CBC suite: a server whose TLS offers nothing
else cannot be reached at all, whatever the account says. This script stands in between, on the
same computer: it speaks a suite MailCraft has (AES-GCM) to the client, and CBC to the server.
Both legs are encrypted; nothing is written anywhere.

    ./mailcraft-legacy-tls-bridge.py --init                       # once: a certificate of its own
    ./mailcraft-legacy-tls-bridge.py --upstream mail.example.org  # https://127.0.0.1:8443 → :443

The certificate it makes is its own (self-signed), so MailCraft trusts it by its fingerprint,
which this script prints at start and stores beside the certificate (`bridge.fingerprint`). The
account's Exchange Web Services address becomes `https://127.0.0.1:8443/EWS/Exchange.asmx`.

This is a workaround, not a cure: turning on the AES-GCM suites on the server itself is the cure
(`docs/exchange-servers.md`).
"""

import argparse
import os
import socket
import ssl
import subprocess
import sys
import threading

HERE = os.path.dirname(os.path.abspath(__file__))
CERT = os.path.join(HERE, "bridge.crt")
KEY = os.path.join(HERE, "bridge.key")
FINGERPRINT = os.path.join(HERE, "bridge.fingerprint")


def make_certificate() -> None:
    """A certificate for 127.0.0.1, and the SHA-256 fingerprint MailCraft is to trust."""
    if not (os.path.exists(CERT) and os.path.exists(KEY)):
        subprocess.run(
            [
                "openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
                "-keyout", KEY, "-out", CERT, "-days", "3650",
                "-subj", "/CN=127.0.0.1",
                "-addext", "subjectAltName=IP:127.0.0.1,DNS:localhost",
            ],
            check=True,
            capture_output=True,
        )
        os.chmod(KEY, 0o600)
    der = subprocess.run(["openssl", "x509", "-in", CERT, "-outform", "DER"], check=True, capture_output=True).stdout
    digest = subprocess.run(["openssl", "dgst", "-sha256", "-r"], input=der, check=True, capture_output=True).stdout
    fingerprint = digest.split()[0].decode()
    with open(FINGERPRINT, "w") as out:
        out.write(fingerprint + "\n")
    print(f"certificate {CERT}\nfingerprint {fingerprint}")


def pipe(source, sink) -> None:
    try:
        while True:
            data = source.recv(65536)
            if not data:
                break
            sink.sendall(data)
    except (OSError, ssl.SSLError):
        pass
    finally:
        for one in (source, sink):
            try:
                one.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass


def serve(client, upstream: str, upstream_port: int, outward: ssl.SSLContext, verbose: bool) -> None:
    """One client connection: one connection to the server, and the bytes between them.

    A held connection is what NTLM's three legs need, so the two are paired for as long as the
    client keeps its own.
    """
    try:
        raw = socket.create_connection((upstream, upstream_port), timeout=20)
        raw.settimeout(None)
        server = outward.wrap_socket(raw, server_hostname=upstream)
        if verbose:
            print(f"  {client.getpeername()[1]}: {client.version()} {client.cipher()[0]} → "
                  f"{server.version()} {server.cipher()[0]}", flush=True)
    except (OSError, ssl.SSLError) as error:
        print(f"  the server could not be reached: {error}", flush=True)
        client.close()
        return
    back = threading.Thread(target=pipe, args=(client, server), daemon=True)
    back.start()
    pipe(server, client)
    back.join(timeout=5)
    for one in (client, server):
        try:
            one.close()
        except OSError:
            pass


def main() -> int:
    parser = argparse.ArgumentParser(description="A TLS bridge for a server that offers only CBC suites.")
    parser.add_argument("--upstream", help="the server to reach, mail.example.org (with --upstream-port, 443)")
    parser.add_argument("--upstream-port", type=int, default=443)
    parser.add_argument("--host", default="127.0.0.1", help="where to listen (loopback only)")
    parser.add_argument("--port", type=int, default=8443)
    parser.add_argument("--cert", default=CERT)
    parser.add_argument("--key", default=KEY)
    parser.add_argument("--init", action="store_true", help="make the certificate and print its fingerprint, then stop")
    parser.add_argument("--verbose", action="store_true")
    options = parser.parse_args()

    if options.init:
        make_certificate()
        return 0
    if not options.upstream:
        parser.error("--upstream is needed (or --init)")

    outward = ssl.create_default_context()
    inward = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    inward.minimum_version = ssl.TLSVersion.TLSv1_2
    inward.load_cert_chain(options.cert, options.key)

    listener = socket.socket()
    listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    listener.bind((options.host, options.port))
    listener.listen(64)
    print(f"bridge: https://{options.host}:{options.port} → https://{options.upstream}:{options.upstream_port}", flush=True)
    if os.path.exists(FINGERPRINT):
        with open(FINGERPRINT) as saved:
            print(f"fingerprint {saved.read().strip()} (what the account trusts)", flush=True)
    while True:
        raw, _ = listener.accept()
        try:
            client = inward.wrap_socket(raw, server_side=True)
        except (OSError, ssl.SSLError) as error:
            print(f"  the client's handshake failed: {error}", flush=True)
            raw.close()
            continue
        threading.Thread(target=serve, args=(client, options.upstream, options.upstream_port, outward, options.verbose), daemon=True).start()


if __name__ == "__main__":
    try:
        sys.exit(main())
    except KeyboardInterrupt:
        sys.exit(0)
