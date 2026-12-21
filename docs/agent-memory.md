---
title: "How to keep a coding agent’s memory across sessions with GitHub"
linktitle: Agent memory
description: "Give a coding agent one Markdown file, verify that a fresh session reads it, and recover a previous decision from Git history."
---

Yesterday you found a useful clue about a checkout timeout. It only happened when someone paid with a gift card. Today you open a new chat. How do you get your coding agent to start with that clue?

Save the clue in a file the agent reads at the start of each session. GitFS keeps that file in a GitHub repository and makes earlier versions available as folders. You decide what the agent should record and when it should read the file.

## Mount a private repository

For this walkthrough, use Linux with [GitFS installed](usage.md#installation) and a private GitHub repository you can push to over SSH. Start with a README on the `main` branch. Use a separate test directory and replace `OWNER/agent` with your repository.

```sh
mkdir memory
gitfs git@github.com:OWNER/agent.git memory \
  -o foreground=true,allow_root=false
```

For a different key, see [SSH options](arguments.md#synchronization-and-identity). You can also [use a local Git remote](mounts.md#local-example) and substitute its mount path for `memory` below.

Leave this terminal open. In a second terminal in the same directory, run `ls memory/`. You should see `current/` and `history/`.

## Give the next session a useful clue

Create `memory/current/memory.md`. Copy the example below or [edit and download the template](https://gitfs.md/templates/memory-md/).

```md
# Project memory

## Decision
Use pnpm for this repo. CI installs from pnpm-lock.yaml.

## Next check
Reproduce the checkout timeout with a gift card before changing retries.
```

Change “gift card” to another example of your choice. Keep that detail out of the next prompt. That gives you a way to check whether the next session actually consulted the file.

Close the editor and run these commands from the directory containing `memory/`.

```sh
cat memory/current/memory.md
gitfs sync --wait memory
```

Wait for `synchronized`. Open the repository on GitHub and check `memory.md` on `main`. GitFS maps `current/` to the branch root, so the file appears at the top level.

## Try it in a fresh session

Give your agent access to the mounted `memory/current/` folder. For this exercise, open that folder as the agent’s working directory. Add the following to the instructions it receives at startup.

> At the start of a session, read `memory.md` if it exists. Before finishing, update the file with any lasting decision, why it changed, and the next check. Keep it short. Leave out credentials, customer data and chat transcripts.

If your project is in another directory, give the agent access to the mount and use the path it can actually open. See how to [set a read rule in Codex](https://gitfs.md/guides/codex-memory/) or [import the note in Claude Code](https://gitfs.md/guides/claude-code-memory/).

Start a fresh session and ask one question.

> What should we try before changing the checkout retry settings? Quote the line you used and tell me which file it came from.

Look for your chosen payment method and the exact sentence from the file. Check the agent’s file reads if your tool shows them. If it guesses, ask it to open `memory.md` directly. A missing file points to the working directory or permissions. A correct answer only after that request points to the startup instruction.

## Recover a decision you want back

Once you have made a second edit and synced it, list the saved versions.

```sh
find memory/history -name memory.md -print
```

Pick an earlier file from the output. Replace the sample path below with yours, then compare it with the current note. A difference makes `diff` exit with status 1.

```sh
old=memory/history/2026-01-15/12-33-26-b6758e0c38/memory.md
diff -u "$old" memory/current/memory.md
```

If you want the entire old note back, copy it over the current file. To preserve other changes, copy only the relevant line in your editor.

```sh
cp "$old" memory/current/memory.md
gitfs sync --wait memory
```

Check GitHub again. The restoration appears as a new commit, and the previous versions remain in the history. When you finish, close the files, leave the mounted directory and press Ctrl-C in the terminal running GitFS.
