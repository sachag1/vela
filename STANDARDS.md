# Standards

What Vela must hold, and how each point is checked. Read this before a change;
a change that makes one of these numbers worse does not ship.

Vela is a free Windows browser made by one person, used every day by people the
author does not know. Reliability comes first, then speed, then new features.

Reference computer for the measures: Ryzen 5 7500F, RTX 5060, 144 Hz screen,
Windows 11, December 2026. Compare a build with the previous one on the same
machine, never with a number from another one.

## Quality

| | Standard | Checked by |
|---|---|---|
| Q1 | Nothing a person has saved is lost: session, spaces, favourites, history and settings survive a power cut, a full disk, a damaged file and Windows shutting down. | Tests in `store.rs`, `safe.rs` and `browser.rs`; closing trial with a separate profile |
| Q2 | No crash and no freeze: nothing coming from a page, a file or the network can panic; no network or large disk work on the window's thread. | Tests, review of each change |
| Q3 | The whole test suite passes, and a fixed defect gets a test whenever it can be tested. | `cargo test --locked -p vela -p vela-shell` |
| Q4 | A failure is told to the person (download, sync, update), never silent. | Review, trials |
| Q5 | The site says only what is true, reads without JavaScript, 3D or video, works with a keyboard and with reduced motion, in all its languages. | Browser check: phone width, right-to-left, script blocked |

## Security

| | Standard | Checked by |
|---|---|---|
| S1 | A web page cannot drive the browser, nor read the history, another site or a local file. | Tests of the address and message filters, review |
| S2 | No update and no store extension is installed without a verified signature; no return to an older version. | Tests in `update.rs` and `extensions.rs` |
| S3 | Tokens are encrypted by Windows and never logged; a private window leaves nothing behind. | Tests, review |
| S4 | On the service, an account reads and writes only its own row. | `backend/schema.sql` compared with the real rules |
| S5 | No known vulnerability in the dependencies; the signing key is visible only to the step that signs; the site sends protective headers. | `cargo audit`, `release.yml`, response headers |

## Speed

| | Standard | Target |
|---|---|---|
| P1 | Window ready, then first page | 600 ms, then 320 ms, at most 5 % more |
| P2 | Processor used by Vela's own process at rest | under 1.5 % of one core |
| P3 | Memory, whole tree: at rest / with seven sites | 100 MB / 295 MB at most |
| P4 | Site, simulated phone: main content / layout shift / blocking | 2.5 s / 0.1 / 200 ms at most |
| P5 | Site: scrolling | 55 frames per second or more, 99 % of frames under 34 ms |

## What does not move without being asked

- Vela's look, its shortcuts and its gestures.
- Existing data and sessions open as before after an update.
- The site's night at sea: the ship, the constellation, the colours, the
  typeface; its films get lighter only when nobody can see the difference.
