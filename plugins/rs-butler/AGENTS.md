# rs-butler

The AI butler (`rs-butler.exe`): a resident, windowless program that watches the machine, tells its owner early, keeps a
ledger, cleans up behind itself and asks a local model what it thinks. Installed by `plugin-launcher install rs-butler`
into `ProgramFiles\rs-butler\`, started at logon by a limited task (`rs-butler`), never elevated.

## Entry & Key Modules

- `src/main.rs` — argument dispatch: no arguments = the resident loop; `--once [--json]` one look (read only),
  `--status [-n N] [--json]` the state file and the ledger's tail, `--doctor` every probe with ok/fail,
  `--rules [--check]` show or check `%LOCALAPPDATA%\WinRust\butler\rules.txt`, `--set k=v` write the `butler` section
  of `config.json`. A windowed exe (`windows_subsystem = "windows"`): the task that starts the resident would give a
  console program a visible console window; a command writes to the stdout its caller gave it, or borrows the console
  of the cmd / PowerShell that ran it (`console()`), and nothing is printed when there is nowhere to write.
- `src/run.rs` — the loop: a 10 s tick (sample → detect → act), a minute step (history, baselines, process rates,
  rules on a clock, state file). One instance: a named mutex `Local\WinRust.Butler`.
- `src/sample.rs`, `procs.rs`, `evtlog.rs` — the readings: CPU/memory/network counters, fixed drives' free space,
  every process in one `NtQuerySystemInformation` call, the System and Application channels' errors (`EvtQuery`, XPath).
- `src/detect.rs` — what becomes a finding: gauges with hysteresis (`Gauge`, `Cooldown`), disk share and megabytes,
  the trend of a filling drive, memory, CPU, traffic above the hour-of-week baseline, known-bad events (`known.rs`),
  WinRust crashes, error bursts, a runaway CPU, a leaking process (`leak()`: the lowest reading of every five minutes
  rising all through a 15, 30 or 60 minute window; one that swells and shrinks again is left alone). Pure.
- `src/boots.rs` — how long the last boot took, from the System log's marks (Kernel-General 12, Kernel-Boot 27,
  Winlogon 7001; the Diagnostics-Performance log needs an administrator): a boot slower than the usual of its kind is a finding.
- `src/quant.rs`, `trend.rs`, `history.rs`, `report.rs` — the hour-of-week p95 baselines, a least-squares line, the
  append-only 16-byte-record series (one value a minute for a week, free space a fortnight), the day in numbers.
- `src/brain/` — the model: `prompt.rs` builds the bracketed vitals and reads the JSON answer (`Diag`), `mod.rs` is the
  one-request-at-a-time client of an OpenAI-compatible `chat/completions` endpoint with a timeout and a doubling cooldown (an absent server: a quarter of an hour at first, doubling from the
  third failure).
- `src/rules.rs`, `sched.rs` — the owner's `rules.txt` (`every 6h clean`, `at "09:00" review`, `on disk_low clean safe C:`)
  and the clocks that fire them.
- `src/exec.rs`, `act/` — what is done: a ledger line first, then a toast, the cleaner, a question to the model.
- `src/text.rs` — every user-visible text, 13 languages, `t!` / `tf!`.

Shared pieces live in `winrust-common`: `http.rs` (WinHTTP, redirects off), `toast.rs` (feature `toast`: an AUMID under
`HKCU\Software\Classes\AppUserModelId\WinRust.Butler` and a WinRT toast), `config.rs`'s `ButlerConfig`.

## Pure / Testable Logic

Everything but the Win32 calls is pure and tested: `detect`, `rules`, `sched`, `quant`, `trend`, `history`, `report`,
`brain/prompt`, `ledger`, `state`, `act/run::command_line`, `text`. In unit tests texts are Russian (`lang!()`).
`--once` and `--doctor` are read-only and safe to run on a developer's machine; `--rules --check` parses without writing.

## Safety Red Lines

- **Never** install, start the resident loop or run `--set` on the live system unless a person asked: `plugin-launcher
  install rs-butler` creates the logon task; `rs-butler` with no arguments is the resident itself.
- The model **never acts**: its `actions` are written to the ledger and shown, nothing else. The only step that starts a
  program is `run` in the owner's `rules.txt`.
- The butler deletes only the user's own `%TEMP%` files untouched for a week (`TempCleaner`), never follows links, and
  only when the drive runs low (`auto_clean`) or a rule says so. `rs-du` is used only when the butler is elevated.
- The API key is read from `api_key_file` at run time and never logged: `Brain::status()` reports the endpoint and the
  model, not the key. Do not write it into the ledger, the state file or a prompt.
- One request in flight, 10 s timeout, a cooldown that doubles to six hours: a down server must not be hammered.

## Check

```powershell
powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -p rs-butler
```
