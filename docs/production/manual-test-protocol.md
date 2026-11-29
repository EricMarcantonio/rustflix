# Manual Test Protocol

Used when a check cannot be automated (window behaviour, keyboard, real decoding, install/upgrade).
A manual result is evidence only if this record is complete.

```
Build:        version / commit sha
Platform:     OS + version, CPU/GPU, display
Server:       Ferrofin/Jellyfin + version, library contents
Tester:       name, date
Artifact:     release/debug build, install method
```

| # | Journey (TEST_STRATEGY §5) | Steps | Expected | Observed | Pass/Fail | Attachments |
|---|---|---|---|---|---|---|
| 1 | Connect and browse | | populated rows, no error state | | | |
| 2 | Search → details → favorite → resume | | state changes persist after restart | | | |
| 3 | Play, pause, seek, tracks, progress | | reported position matches UI | | | |
| 4 | Server disconnect mid-session | | clean error/continued playback | | | |
| 5 | Download lifecycle | | queue reflects each action | | | |
| 6 | Kill mid-download, relaunch | | `.part` preserved, job resumes | | | |
| 7 | Offline playback | | plays with network off | | | |
| 8 | Low disk / corrupt part / missing file | | explicit error, no data loss | | | |
| 9 | Upgrade from previous release | | profiles/settings/downloads intact | | | |
| 10 | Uninstall / data retention | | documented behaviour matches | | | |

Notes on limitations discovered go to `docs/production/PLATFORM_SUPPORT.md`; defects get an issue with
the `regression` label when they used to pass.
