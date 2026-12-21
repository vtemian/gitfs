---
title: Do you need a vector database for agent memory?
description: Try three payment notes in a literal search. See when a startup file is enough, when an index helps and when to test semantic retrieval.
date: 2026-12-20
topic: Retrieval
weight: 4
---

If the question is “what should I work on next?”, give the agent one short file with a known path. Add a rule to read it at startup. There’s no need to search for something you can open directly.

The harder question is “have we seen a customer charged twice before?” The person who solved it may have written “duplicate charge” or “double charge”. A folder can preserve the answer for years while a simple text search keeps missing it.

## Try three notes

Search these sample files for `payments`, then try `charged twice`. This example runs in your browser and uses the same literal, case-sensitive matching rule as GitFS.

{{< note-search >}}

The first query finds `checkout.md` and `support.md`. Only one of those notes concerns duplicate charges. The second query misses both relevant notes. Speeding up the lookup won’t change which documents match.

## Choose a way to find the answer

**A known file.** Keep the active decision, the reason and the next check in [a short memory.md](/templates/memory-md/). Tell [Codex](/guides/codex-memory/) or [Claude Code](/guides/claude-code-memory/) how to find it. Move finished work out of the startup file so each session reads only what it needs.

**A stable identifier.** For an incident number, error code or exact phrase, start with a literal search. If repeated scans get expensive, GitFS can [index one directory](/docs/arguments/#agent-search). It returns matching filenames in sorted order. The caller opens the files and decides which evidence matters. Subdirectories are excluded and the index is bounded at 4,096 entries and 8 MiB of file contents.

**A question in different words.** [Semantic retrieval](https://developers.openai.com/api/docs/guides/retrieval) can bring back related passages even when the words differ. One option is to embed the notes and use [vector similarity search in Postgres](https://github.com/pgvector/pgvector). Keep a path and revision with each result so the agent can check the original text. When a note is deleted or corrected, update the search index too.

## What indexing changed in our test

We timed a fresh process looking for the exact phrase `escalate to payments` across 1,000 files. Each query had ten known matches. These are warm medians from the [Linux read benchmark](https://github.com/vtemian/gitfs/blob/main/benchmarks/memory/index.md).

| Lookup method | Median |
|---|---:|
| Read every file through GitFS | 8.37 ms |
| Read every file in a Git checkout | 7.51 ms |
| Query the GitFS index | 1.50 ms |

When we [gave both readers the same index](https://github.com/vtemian/gitfs/blob/main/benchmarks/memory/paired-index.md), a separate service on a plain checkout took 1.246 ms and GitFS took 1.278 ms. The gain came from avoiding the scan. These experiments measured exact matches. We [timed the first query after a write](/blog/search-agent-memory-after-a-write/) separately.

## Test the questions that go missing

Pick a handful of real questions and write down which note answers each one. Include an exact ID, a paraphrase, a superseded decision and a question with no answer. Try the simplest method first.

If paraphrases keep failing, run the same questions through a semantic index. Check how often the correct, current note appears in the first few results and how often an unrelated note looks convincing. That gives you a reason to keep the extra system, or a reason to leave it out.
