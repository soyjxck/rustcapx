# Reporting a RustCapX security issue

If opening a recording runs unexpected code, an export writes outside the selected folder or someone can access your data without permission, treat it as a potential vulnerability.

## Update integrity

Start with a trusted copy of RustCapX. The updater uses the public key built into that copy to verify a separate `.zip.sig` signature over the complete release ZIP. An update requires this signature even when the Windows executables have no Authenticode certificate. An existing Authenticode installation also checks for the same publisher certificate.

If verification fails, keep the current installation and avoid running files from the rejected update. See [updates and recovery](rust/README.md#updates-and-recovery) for manual installation and backup instructions. Report suspected tampering, a compromised signing key or an update that installed despite a failed check privately. Include the release tag and asset name if available.

## Report privately

Sign in to GitHub and [report a vulnerability privately](https://github.com/soyjxck/rustcapx/security/advisories/new). You can also open **Security → Report a vulnerability** in the RustCapX repository.

If the form is unavailable, [check existing issues](https://github.com/soyjxck/rustcapx/issues) for a request to enable reporting. If needed, open a blank issue with only the following text in the title and body.

> Please enable GitHub private vulnerability reporting for RustCapX.

Leave out the affected feature, version, reproduction steps and attachments. Wait for the private form or a private channel published in this policy before sending details. Keep them out of public issues, pull requests and discussions.

Include what you can safely share.

- RustCapX version or commit, Windows version, affected feature and whether you used a portable package or built from source.
- What you expected, what happened and who could be affected.
- The smallest steps that demonstrate the problem, using [synthetic data](fixtures/synthetic/recordings/) where possible. Mention any permissions or optional tools involved. Skip any step that could put your data or another person at risk.

Never include passwords, access tokens, cookies or private keys, even in a private report. If a credential was exposed, revoke or rotate it with its provider.

## Sharing diagnostic information

Keep raw recordings, event traces, crash dumps and full logs out of public reports. Recordings and analysis exports can include application names, local paths, hardware details and personal labels. Review even a summary before sharing it. Use a short redacted error message or an example with invented values.

For ordinary bugs such as a missing HUD or incorrect FPS, follow the [bug reporting guide](CONTRIBUTING.md#report-a-bug). The [sample runs](rust/README.md#try-it-without-a-game) can help demonstrate an analysis or replay issue without sharing game data.
