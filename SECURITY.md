# Security policy

## Report a problem

Please do not open a public issue. Use [private vulnerability reporting](https://github.com/HYPExMon5ter/hypewave/security/advisories/new) on GitHub instead. Include the version, your operating system, the steps to reproduce the problem and what an attacker could do with it.

## Supported versions

HYPEWave is in early development. Fixes are made on the `master` branch and in the newest release.

## What is in scope

- Opening `.hypewave` files, Wave Link settings or sound files
- Network audio pairing and encryption
- Local agent control and the Stream Deck plugin
- Downloading updates and the Windows virtual cable installer
- The optional usage collector

Audio plugins run in a separate process so a crash cannot stop the mixer. That process still has your user permissions and is not a security sandbox. Only install plugins you trust.
