# Goal 22 acceptance

Contract: [Files feel native](goals/archive/22-files-feel-native.md).

## Done-when status

1. **Automated behaviour.** Covered by the Headless and mt-core suites, which shipped with lanes 22-A (#82) and 22-B
   (#83). CI passed on both merges.
2. **Windows manual check.** PASS on 2026-11-30. Details are in the next section.
3. **Docs.** `README.md` and `docs/architecture.md` describe the sidebar, the view button, drag-and-drop and live
   reload. They landed with the lanes.
4. **`check ci` and review.** Both lanes merged with CI green. Their GPT reviews converged to P3 findings plus
   owner-accepted residuals.

The owner accepted the remaining lane 22-B residuals on 2026-11-27 and 2026-11-28. They are listed in `docs/TODO.md`
under "Goal 22 lane 22-B residuals".

## Windows manual check (Done when 2)

- **Build:** release build of main `cd93066`, SHA-256
  `D3742EA7716978E54BB66D85C32A5D9C6D3C9932EEDCA3A8A9EDEA50C4C9F102`.
- **Desktop:** Windows 11 x64 build 26300, active RDP session.
- **Isolation:** a fresh, isolated profile.
- **Document:** a synthetic Markdown file outside any workspace, opened from the command line.

The latency is the time from the external action until the app's UI showed the change. UI Automation polled every
0.1 s.

| External action | App result | Latency |
| --- | --- | --- |
| Notepad saves an appended line | The clean tab reloads and shows the new line | 0.76 s |
| The file is renamed away | The "Moved or deleted on disk" banner appears | 0.70 s |
| The file is renamed back | The banner clears | 0.93 s |
| The file is deleted | The "Moved or deleted on disk" banner appears | 0.92 s |

No error notice appeared during the check. The file stayed writable to Notepad while MarkTurbo had it open: Notepad's
save succeeded.

Observation (P3, not a Done-when item): once the file is deleted, the banner still offers Compare and Use disk version,
although no disk version exists.
