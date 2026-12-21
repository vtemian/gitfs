---
title: Load Git-backed memory in Claude Code
linktitle: Claude Code memory
description: Import a reviewed memory.md into CLAUDE.md, verify what a new Claude Code session loads and keep the note’s history on GitHub.
weight: 30
---

Claude Code can load a Markdown file when it reads project instructions. That makes a small, reviewed decision log a good candidate for an import. Only import content you trust. Anyone who can change the note could affect the instructions in your next session.

## Choose a file to load

Claude Code’s [built-in auto memory](https://code.claude.com/docs/en/memory) uses its own `MEMORY.md`. In this example you choose a separate file named `memory.md` and keep it in Git. Creating it leaves the built-in feature alone.

Follow the [GitHub setup](/docs/agent-memory/#mount-a-private-repository) in a fresh test directory. Use that directory as your Claude Code project root. With the mount running, save a short [memory template](/templates/memory-md/) and read it before importing it. Keep the mounted folder out of any parent source repository.

```text
project/
├── CLAUDE.md
└── memory/
    ├── current/
    │   └── memory.md
    └── history/
```

## Import the reviewed note

Add the following line to the project’s `CLAUDE.md`. Put it on its own line outside any code block.

```text
@memory/current/memory.md
```

Claude Code resolves [relative imports](https://code.claude.com/docs/en/memory) from the file containing the import. If your instructions are in `.claude/CLAUDE.md`, the equivalent line is `@../memory/current/memory.md`.

Keep the import short. For a large archive, import a one-paragraph summary and have Claude read individual notes when needed.

## Check a new session

1. Put a distinctive test detail in the note, such as a payment method you want to check. Save the file.
2. Launch `claude` from the project root with the mount already available. Use `/memory` to inspect the loaded files.
3. Ask “Which payment method should I try first? Quote the sentence that tells you.” Leave the actual answer out of the question.
4. Edit the note in your terminal, close it and start another fresh session. Ask the same question. The quote should follow the new text.

The import supplies context at load time. If you edit the note during a session, ask Claude to read the file again before relying on the change. If the file never appears, check the relative path and whether you started Claude Code in a mode that skips project instructions.

## Save a decision on purpose

An import reads a file. To keep the next decision, ask Claude to edit `memory/current/memory.md` and show the change. Keep normal edit approvals enabled. Close the file and review the local copy from the project root.

```sh
cat memory/current/memory.md
```

To [confirm the push](/docs/synchronization/#check-a-push), open the notes repository on GitHub. Keep the mount open while GitFS commits and pushes. Refresh `memory.md` on `main` until the new decision appears.

If you need the earlier wording, [compare snapshots and restore the note](/docs/agent-memory/#recover-a-decision-you-want-back). Close the session, leave the mounted folder and run `umount memory` from the project root.
