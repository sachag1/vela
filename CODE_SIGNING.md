# Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org).

## What is signed

Only `vela.exe`, the Vela browser itself, as published on the [releases page](https://github.com/sachag1/vela/releases). It is built from this repository by the [Release workflow](.github/workflows/release.yml) on GitHub-hosted runners, then sent to SignPath for signing. Nothing built on a personal computer is signed.

Vela contains no proprietary component. It runs on the Microsoft Edge WebView2 Runtime, which is part of Windows and is not shipped with Vela.

## Team and roles

Vela is maintained by one person.

- Committer and reviewer: [Sacha Ganem](https://github.com/sachag1). Changes from other contributors are reviewed by him before they are merged.
- Approver: [Sacha Ganem](https://github.com/sachag1). Every signing request is approved by hand.

The GitHub and SignPath accounts involved use multi-factor authentication.

## Privacy

Vela has no analytics and no telemetry. Apart from the few requests listed in [PRIVACY.md](PRIVACY.md) (such as checking GitHub for a new version), it does not transfer any information to other networked systems unless specifically requested by the user. PRIVACY.md describes what is sent, to whom and when.
