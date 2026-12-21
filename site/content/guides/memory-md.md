---
title: A memory.md template for coding agents
linktitle: memory.md template
description: Edit and download a Markdown file with one project decision and a next step. Give your coding agent a starting point for the next session.
url: /templates/memory-md/
weight: 10
---

What would save you ten minutes tomorrow? Keep one decision, its reason and the next check in a short Markdown file. Edit this example and download it. Changes stay in this tab until you copy or download them.

{{< memory-note >}}

## Pick what to keep

A line like “checkout is broken” leaves the next session guessing. “Reproduce the timeout with a gift card before changing retries” says what to test and why the test comes first.

- **Decision.** Pair the rule with evidence. A lockfile explains why this repository uses pnpm.
- **Next check.** Name one thing to try and the condition that would change the plan. Replace that line once you know the outcome.
- **Leave out** credentials, private customer data and logs. A removed line can still be present in Git history.

## Give the file to your agent

Put the downloaded file where your agent can read it. Add a startup instruction that points to its actual path.

> Read `memory.md` before starting work. If the project contradicts a note, show me the conflict. Before finishing, record the decision we made and the next check.

You can use this file on its own. For version history, save it as `memory/current/memory.md` on a [GitFS mount](/docs/agent-memory/). Ask the next session to quote the decision without including the answer in your question.
