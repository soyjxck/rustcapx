# Reporting a RustCap security issue

If a recording can trigger unexpected code execution, data escapes a folder you selected, or someone can access private data without permission, treat it as a potential vulnerability.

## Report privately

If GitHub shows **Security → Report a vulnerability** in this repository, use that private form. If the button is missing, keep the details private until the maintainers publish a private reporting channel. Avoid posting vulnerability details in issues, pull requests or discussions.

Include what you can safely share.

- RustCap version or commit, Windows version and the affected feature.
- What you expected, what happened and who could be affected.
- The smallest steps that demonstrate the problem, using synthetic data where possible. Mention any permissions or optional tools involved.

Never include passwords, access tokens, cookies or private keys, even in a private report. If a credential was exposed, revoke or rotate it with its provider.

## Sharing diagnostic information

Keep raw recordings, event traces, crash dumps and full logs out of public reports. Recordings and analysis exports can include application names, local paths, hardware details and personal labels. Review even a summary before sharing it. Use a short redacted error message or an example with invented values.

For ordinary bugs such as a missing HUD or incorrect FPS, use the **Bug report** issue form. The [sample runs](README.md#get-started) can help demonstrate an analysis or replay issue without sharing game data.
