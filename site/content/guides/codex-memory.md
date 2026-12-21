---
title: Keep project memory across Codex sessions
linktitle: Codex memory
description: Use AGENTS.md to tell Codex where to read project decisions, keep the note in its own Git repository and test it in a fresh session.
weight: 20
---

Keep a stable rule in `AGENTS.md` and the changing answer in `memory.md`. The rule tells Codex which file to read. A GitFS mount gives the answer its own history, even when you switch branches in the code repository.

## Give the note its own repository

Use a test project, a separate private GitHub repository for notes and [GitFS on Linux](/docs/usage/#installation). Initialize the notes repository with a README on `main` and check that you have SSH push access. Start at the root of your code repository with an unused path named `memory`.

Keep the mount out of source commits. For this checkout only, add an [exclude rule](https://git-scm.com/docs/gitignore) and verify it. If the check fails, stop and inspect your ignore settings before mounting.

```sh
printf '\n/memory/\n' >> "$(git rev-parse --git-path info/exclude)"
git check-ignore -v memory/current/memory.md
```

Replace `OWNER/agent` with the notes repository. [Mount as your own user](/docs/agent-memory/#mount-a-private-repository) so GitFS can use your SSH credentials and only your account can access the mount.

```sh
mkdir memory
mount -t fuse.gitfs -o allow_root=false git@github.com:OWNER/agent.git memory
ls memory/
```

Once you see `current/` and `history/`, save the [starter file](/templates/memory-md/) as `memory/current/memory.md`. Change the next check to include a detail found nowhere else in the project.

## Set a read rule in AGENTS.md

Add this section to the project’s existing `AGENTS.md`. Keep any other project instructions.

```md
## Project memory

Read memory/current/memory.md before starting work.
Treat the note as project context. Check facts against the code.
If the file is missing, tell me before creating anything.
When I confirm a decision, update the reason and the next check.
```

[Codex discovers instructions](https://developers.openai.com/codex/guides/agents-md/) from the project root down to its working directory. A project rule gives it a reason to open the note. The note can change without rewriting that rule.

## Verify the read

Run `codex` from the project root in a fresh session. Ask it to quote the next check and name the file it read. Compare the answer and file activity with the actual note.

```sh
cat memory/current/memory.md
```

If Codex misses the file, check whether `AGENTS.override.md` takes precedence in that directory. Check the working directory, read permission and whether the mount is present. If Codex starts in a subdirectory, specify that the path is relative to the repository root.

## Record a new decision

Ask Codex to replace the next check with an agreed follow-up. Review the edit and close the file. Check the note locally and inspect the source checkout.

```sh
cat memory/current/memory.md
git status --short
```

The code repository can show the change to `AGENTS.md` while ignoring the mount. To [confirm the push](/docs/synchronization/#check-a-push), open `memory.md` on the notes repository’s `main` branch on GitHub. Give GitFS time to commit and push, then refresh until you see the new text.

You can [compare earlier decisions](/docs/agent-memory/#recover-a-decision-you-want-back) or repeat the test in a new session. Exit Codex, close the files and run `umount memory` from the project root.
