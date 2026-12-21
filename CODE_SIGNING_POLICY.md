# Code signing policy

Free code signing provided by [SignPath.io](https://signpath.io), certificate by [SignPath Foundation](https://signpath.org).

## Scope

The signed Windows artifact is the installer `K7_<version>_x64-setup.exe`, built by
GitHub Actions (`.github/workflows/release.yml`) from a tagged commit of this public
repository on a GitHub-hosted runner. The bundled `echo-sync` tool belongs to the
[EchoPod](https://github.com/BasilSkyWalk/echopod) project (GPL-3.0) and is not signed
with this project's certificate.

## Team roles

| Role | Who |
|---|---|
| Committers and reviewers | [@maybetmarangon](https://github.com/maybetmarangon) |
| Approvers (approve every signing request) | [@maybetmarangon](https://github.com/maybetmarangon) |

All team members use multi-factor authentication on GitHub and SignPath.

## Privacy policy

This program will not transfer any information to other networked systems unless
specifically requested by the user or the person installing or operating it. The only
automatic requests (the app update check and the EchoPod firmware/theme listings) send no
personal data. See [PRIVACY.md](PRIVACY.md) for the full list.
