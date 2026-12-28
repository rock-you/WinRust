# Topbar and global atom exhaustion

On Windows 11 build 26300.10075, a long-running replacement taskbar could
accumulate enough shared shell transfers to prevent system dialogs from
opening. Windows keeps [global string atoms](https://learn.microsoft.com/windows/win32/dataxchg/about-atom-tables)
until their reference counts reach zero, even after the process exits.

## Tray delivery

The tray releases a transfer when it receives `WM_USER + 238` and the
`lParam` identifies a transfer addressed to the current process. The
observed 32-character atom name encodes three 64-bit words in six-bit
groups, least significant bits first. They contain the `MARC` tag, a
handle and the recipient PID. This is an observed Windows implementation
detail. Unrecognized formats follow the existing window procedure.
Other messages have different ownership rules.

The release runs by default. It does not scan the atom table or remove
entries left by previous processes. A focused test uses a second process
and a real `SHAllocShared` transfer on systems with this format.

```powershell
cargo test --locked -p topbar --bin topbar tray::delivery::tests -- --include-ignored
```

## Optional recovery for uneven availability

On the affected build, new atom allocations could still fail on individual
logical processors even when the table had free space. See the independent
[per-processor measurements](https://github.com/Ikkoru/windows-atom-drift).

To opt in, set `WINRUST_TRAY_ATOM_RESERVE=1` in the environment inherited by
topbar before it starts. Unset it before the next start to disable the worker.
By default the worker is off. It is skipped on systems with multiple processor
groups.

Once per minute a dedicated thread tests up to 24 temporary atoms per
allowed logical processor. If a processor has fewer available, the worker
tries to bring it up to 192 by allocating on a processor with spare capacity
and releasing on the depleted one. It moves at most 96 slots per batch and
leaves a reserve of 192 on the donor. It changes only its own thread affinity
and releases only references it acquired. This cannot create capacity when
the whole table is full.
