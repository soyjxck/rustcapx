# Reporting a RustCap security issue

If opening a recording runs unexpected code, an export writes outside the selected folder or someone can access your data without permission, treat it as a potential vulnerability.

## Report privately

Use **Security → Report a vulnerability** if that option appears in this repository. If the button is missing, keep the details private until the maintainers publish a private reporting channel. Avoid posting vulnerability details in issues, pull requests or discussions.

Include what you can safely share.

- RustCap version or commit, Windows version, affected feature and whether you used a portable package or built from source.
- What you expected, what happened and who could be affected.
- The smallest steps that demonstrate the problem, using [synthetic data](fixtures/synthetic/recordings/) where possible. Mention any permissions or optional tools involved. Skip any step that could put your data or another person at risk.

Never include passwords, access tokens, cookies or private keys, even in a private report. If a credential was exposed, revoke or rotate it with its provider.

## Sharing diagnostic information

Keep raw recordings, event traces, crash dumps and full logs out of public reports. Recordings and analysis exports can include application names, local paths, hardware details and personal labels. Review even a summary before sharing it. Use a short redacted error message or an example with invented values.

For ordinary bugs such as a missing HUD or incorrect FPS, follow the [bug reporting guide](CONTRIBUTING.md#report-a-bug). The [sample runs](rust/README.md#try-it-without-a-game) can help demonstrate an analysis or replay issue without sharing game data.
