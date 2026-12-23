# Security Policy
## Supported versions
Security fixes are provided for the latest published release of WinRust.
Older releases are unsupported; please update to the latest release before reporting an issue.
## Reporting a vulnerability
Please report security vulnerabilities privately using GitHub's **Report a vulnerability** feature:
https://github.com/HuhDept/WinRust/security/advisories/new
Do not report undisclosed vulnerabilities in public Issues, Discussions, pull requests, or Discord.
If that page is unavailable, message Lemxy privately on Discord: https://discord.gg/5H4r7kBsxP
Please include, when possible:
- The affected WinRust version or commit and Windows version.
- The security impact and conditions required to reproduce it.
- Clear reproduction steps or a minimal proof of concept.
- Any relevant logs or screenshots, with personal data and secrets removed.
We aim to acknowledge reports within 7 days and provide an initial assessment within 14 days.
Please allow time for investigation and a fix before making the report public; we will coordinate disclosure
with the reporter.
There is currently no bug bounty program. Please avoid accessing data that is not yours,
disrupting services, or testing against other people's systems.

## Named pipes (audited 2026-12-17)

Every named pipe the shell ships serves its answers with a DACL of SYSTEM + Administrators + the current
user (`winrust_common::pipesec`), because a Windows default pipe DACL lets other local users read the
answers — harmless for capture command lines, not for file contents or recognized screen text. The full
surface, verified per call site of `CreateNamedPipeW`:

| Pipe server | Answers carry | DACL |
|---|---|---|
| `rust-capture` (`main.rs`) | screenshot commands, OCR text of the screen | `pipesec::for_current_user()` |
| `photoview` quicklook (`quicklook.rs`) | quicklook file contents | `pipesec::for_current_user()` |
| `rs` search service (`rust-search/main.rs`) | file paths; also honors its `--allow` SDDL variant | own SDDL DACL |
| `winrust_common::pipesec` selftest | test traffic only | the module's own builder (the test subject) |

Any new pipe server must go through the same review: if the answers name files, quote screen text or
leak commands, serve them through `pipesec` (or an explicit SDDL) — never the default DACL.
