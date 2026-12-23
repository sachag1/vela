# Code signing policy

Releases do not carry a Windows (Authenticode) signature yet, so SmartScreen warns the first time. What exists today: every release lists the SHA-256 of its files, and Vela installs an update only if it carries Vela's own signature (Ed25519). The rules below are the ones a Windows signature will follow.

## What will be signed

Only `vela.exe`, the Vela browser itself, as published on the [releases page](https://github.com/sachag1/vela/releases). It is built from this repository by the [Release workflow](.github/workflows/release.yml) on GitHub-hosted runners, then sent for signing. Nothing built on a personal computer is signed.

Vela contains no proprietary component. It runs on the Microsoft Edge WebView2 Runtime, which is part of Windows and is not shipped with Vela.

## Team and roles

Vela is maintained by one person.

- Committer and reviewer: [Sacha Ganem](https://github.com/sachag1). Changes from other contributors are reviewed by him before they are merged.
- Approver: [Sacha Ganem](https://github.com/sachag1). Every signing request is approved by hand.

## Privacy

Vela has no analytics and no telemetry. Apart from the few requests listed in [PRIVACY.md](PRIVACY.md) (such as checking GitHub for a new version), it does not transfer any information to other networked systems unless specifically requested by the user. PRIVACY.md describes what is sent, to whom and when.
