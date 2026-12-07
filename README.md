# SigmaMail

![SigmaMail icon](assets/app-icon/source/mailcraft.svg)

SigmaMail is OpenW4's desktop client for mail, calendars, contacts and tasks, based on [MailCraft](https://github.com/UCSLabs/mailcraft).

Windows MSI and portable ZIP, Linux packages and the macOS disk image will be published on [SigmaMail Releases](https://github.com/OpenW4/SigmaMail/releases). [GitHub Actions](https://github.com/OpenW4/SigmaMail/actions) runs package acceptance.

## Build from source

```sh
git clone https://github.com/OpenW4/SigmaMail.git
cd SigmaMail
cargo run --release --locked -p mailcraft -- --sample
```

SigmaMail uses the same per-user profile across its installed and portable builds: %APPDATA%/SigmaMail on Windows, ~/Library/Application Support/SigmaMail on macOS, and $XDG_CONFIG_HOME/sigmamail (or ~/.config/sigmamail) on Linux. To open an existing MailCraft mailbox, pass its file path with `--mailbox`. The Cargo package names retain their upstream names.

See [architecture](docs/architecture.md), [interoperability limits](docs/gaps.md) and [control protocol](docs/control-protocol.md). Report issues in [OpenW4/SigmaMail](https://github.com/OpenW4/SigmaMail/issues).

## Release configuration

Set the repository variables SIGMAMAIL_RELEASE_PUBLIC_KEY and optionally
SIGMAMAIL_RELEASE_SPARE_PUBLIC_KEY to OpenW4's Ed25519 public keys. The protected
release environment uses the matching private key in MAILCRAFT_RELEASE_KEY.
The update checker queries only OpenW4/SigmaMail Releases. Without a configured public key, SigmaMail cannot install a downloaded update.

For OAuth in release builds, configure SIGMAMAIL_MS_CLIENT_ID as a repository
variable, and MAILCRAFT_GOOGLE_CLIENT_ID and MAILCRAFT_GOOGLE_CLIENT_SECRET as
repository secrets using OpenW4's OAuth registrations.

## Credits

SigmaMail is available under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE). [NOTICE](NOTICE) and [ATTRIBUTION.md](ATTRIBUTION.md) credit MailCraft contributors and third-party assets.
