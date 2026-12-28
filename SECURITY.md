# Reporting a security issue

If a bug might expose private messages, recovery keys, accounts, devices or the update process, avoid posting the details in a public issue, pull request or screenshot.

Use [GitHub private vulnerability reporting](https://github.com/ctrespoo/salve/security/advisories/new) to send the report directly to the maintainers. If the private form is unavailable, open a public issue asking the maintainers for a private contact, without any details of the problem.

Include the affected version or commit, platform, settings and provider capabilities, the expected behavior, the impact and the smallest safe reproduction using your own test accounts. An English or Portuguese report is welcome. Remove account names, access tokens, private keys, recovery codes, provider cookies and message contents. Never upload a data directory or an unedited log.

## Scope and handling

Maintenance covers the [latest release](https://github.com/ctrespoo/salve/releases/latest) and the current default branch. Maintainers should reproduce the issue with isolated accounts, agree on a fix privately, test affected targets and coordinate a release and disclosure. There is no response-time guarantee.

Report a problem with a provider or dependency to its own security contact as appropriate. Please let Salve maintainers know privately about the effect on this client. Never test against other people's accounts or live infrastructure without permission.

Read [Privacy and interoperability](docs/privacy.md) for the storage and trust model, and [Releases](docs/releases.md) before handling signing keys.
