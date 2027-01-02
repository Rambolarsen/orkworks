---
type: "User Guide"
title: "Move a workspace's sessions to SQLite"
description: "How to back up, move, recover and restore a workspace's saved sessions with the offline storage command on Apple Silicon Macs."
tags: ["orkworks", "user-guide", "privacy"]
---

# Move a workspace's sessions to SQLite

OrkWorks saves sessions as JSON files. With thousands of saved sessions the
session list becomes slow. A workspace can keep them in one SQLite database
instead. OrkWorks never moves a workspace by itself.

> **Availability:** the command below works in signed packages for Apple Silicon
> Macs built after this guide was added, and in source builds with the
> `sqlite-activation` feature. Other builds answer that they cannot manage
> workspace storage. Published installers up to `v0.2.0` cannot do this.

## Before you start

- After the move, only OrkWorks builds that support SQLite can open the workspace.
  Do not open it in `v0.2.0` or older.
- There is no way back to JSON that keeps later work. Restoring the backup returns
  the workspace to the moment of the backup.
- You need free space for a full backup and about eight times the size of the
  session records.
- Close OrkWorks and stop every coding tool that it started.

## Move a workspace

Run these in Terminal, outside OrkWorks, with the path of your workspace folder:

```sh
OW=/Applications/OrkWorks.app/Contents/Resources/orkworksd
"$OW" workspace-storage inspect ~/code/my-project
"$OW" workspace-storage switch ~/code/my-project
```

`inspect` changes nothing. `switch` shows its plan and asks you to type two
confirmations: that every coding tool has stopped, and that you want the move. Then
it makes a backup and moves the sessions. If it is interrupted,
run `inspect` again. It names the `recover` command to use.

In the moved workspace the list shows running sessions. Open **All sessions** to
browse and search past ones.

## Back up and restore

```sh
"$OW" workspace-storage backup ~/code/my-project
"$OW" workspace-storage restore ~/code/my-project <backup folder>
```

Backups go to `~/.orkworks/backups/` unless you add `--backup-dir <folder>`.
A restore replaces everything saved after that backup. Sessions you
deleted since then come back.

## Copies that stay behind

**Deleting a session in a moved workspace does not delete its older copies.** The
JSON files from before the move stay in the workspace's storage folder, and OrkWorks
never deletes a backup. This also applies to sessions that OrkWorks deletes
automatically. The [privacy guide](privacy-requests.md) says where to look.
