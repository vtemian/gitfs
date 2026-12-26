# Agent memory on Bastion

For trials with Claude Code and Codex, see the [ten-session recovery benchmark](sessions/). It compares unversioned Markdown, Git with a commit on every save and GitFS 3.0.0 on Linux. The Bastion experiments below use deterministic workloads.

**For a single writer that saves complete notes, start with the [periodic Git script](periodic.sh).** Both designs let an unprivileged agent use plain files while the host holds the Git checkout and handles synchronization. The script recovered automatically after a host process crash and made directory scans much faster. GitFS was useful for long-lived file handles, fast explicit handoffs and access to historical snapshots.

For read-only agents that search many notes, the [optional directory index](index.md) returns matching filenames through a single extended attribute read. The [same index on a plain checkout](paired-index.md) made warm queries slightly faster through a separate Unix socket service. GitFS synchronized peer edits faster than the periodic script in explicit sync tests.

The [long-running memory suite](longrun/README.md) compares plain Markdown, two Git workflows and GitFS across overwrites, concurrent agents, interrupted writes and sync failures. No store won everywhere.

[Long-lived searches](resident.md) use the same directory handle for successive queries. The Linux development CLI supports `gitfs search --stdin DIRECTORY` for line-by-line requests. See the [single-thread and worker pool comparison](dispatch.md) for timings with one and four readers. The [answer cache benchmark](answers.md) covers answer reuse, distinct searches and checkout correctness.

For agents that edit and search the same directory, the [native Linux tests on Bastion](writable-bastion.md) measure the cost of enabling search, tracking changes and refreshing the index after a save. The [ioctl comparison](writable-ioctl.md) shows what changes when Linux stops forwarding capability probes on each save. The [Docker Desktop runs on an Apple M1 Max](writable-index.md) use the same writable mount workload.

## Working prototype

The [file-only agent](agent.rs) reads a preference and a task, replaces the task via a temporary file and rename, then waits. The host kills that process as soon as the agent reports closing the file. A new process on another checkout must recover both the preference and the new task. The [demo transcript](results/demo.txt) includes the resulting Git commits.

| What the agent sees | What the host runs |
|---|---|
| `/memory/preferences.md` and `/memory/next.md` | GitFS 2.2.0 with one writable mount and a separate read-only mount, each using its own persistent `repo_path` |
| The same two files | Two ordinary Git clones. A writer loop stages changes under `memory/`, commits only if changed, and retries unpushed commits. A reader loop pulls with `--ff-only` |

The runner bind-mounts only the memory subdirectory inside each chroot. The reader bind is read-only. Each static agent runs with UID and GID 65534, a cleared environment, no Git executable, and no repository metadata in its view. The whole experiment runs in private mount and network namespaces. Use this fixture only with trusted test code. All data is synthetic. The agent follows deterministic instructions, with no model or inference time involved.

## Results

The original package measurements below are preserved. See the [first read optimizations](reads.md), [inode invalidation](invalidation.md), [directory entry expiry](entries.md), [kernel page reuse](pages.md), [zero-message opens](open.md), [batched directory metadata](lookup.md), [read-only metadata retention](retention.md), [directory name reuse](names.md) and [file descriptor overhead](descriptors.md) for newer builds.

Bastion, December 16, 2026. Times are **median / p95 in milliseconds**, lower is better. Each row has ten measurements per implementation, with one warmup excluded. The nearest-rank p95 is the slowest sample at this size.

| Operation | GitFS | Git script |
|---|---:|---:|
| Set up writer and reader, automatic mode | 84.38 / 122.35 | 33.53 / 48.38 |
| Automatic, note closed to remote commit | 1,011.71 / 1,030.02 | 531.19 / 988.18 |
| Automatic, note closed to reader visibility | 1,531.68 / 1,893.29 | 1,018.31 / 1,625.92 |
| Explicit, note closed to confirmed push | 6.79 / 9.51 | 23.21 / 25.62 |
| Explicit, note closed through reader sync | 11.78 / 15.03 | 40.24 / 43.56 |
| Recall the preference and task by name | 2.75 / 7.48 | 1.98 / 2.08 |
| Search 1,000 individual Markdown notes | 402.66 / 472.37 | 9.61 / 10.55 |
| Search the same 1,000 records in one TSV | 5.13 / 11.79 | 3.01 / 3.59 |

[Background handoffs](results/handoff.csv) · [Explicit handoffs](results/flush.csv) · [Reads](results/search.csv) · [Idle CPU](results/idle.csv) · [Failure cases](results/probes.csv)

**One second means different things.** GitFS waits a second after the last edit. The script sleeps a second between attempts and can catch a write immediately before a tick. The automatic results measure these scheduling choices. In explicit mode the host runs `gitfs sync --wait` or calls the script with `once`, first on the writer and then on the reader. Both use a 60-second background interval during this test. A local Git remote favors short operations. GitHub latency could dominate both.

**Retrieval depends on layout.** The scan reads 1,024,000 bytes in either format, searches for the same phrase and checks all ten IDs. The single file avoids thousands of file operations over FUSE. It also concentrates writes into one file, so keep it as a generated read index if several agents can update memory. No indexing, embedding or ranking cost is included.

**Idle overhead.** Over one 15-second window per pair, GitFS used 40 ms CPU total and the two shell loops used 270 ms. Linux process accounting included reaped children at 10 ms resolution. These short measurements show the cost of repeatedly starting Git processes at this polling rate. They are too coarse for capacity planning.

## Failure and concurrency checks

The first row summarizes the automatic handoffs. Each of the five additional [probes](probes.rs) ran three times per implementation on fresh stores. I checked final contents, commit counts and repository integrity across all 74 handoff and probe repositories, including warmups.

| Scenario | GitFS | Git script |
|---|---|---|
| Agent killed after closing a complete note, host alive | All ten automatic handoffs succeeded | All ten succeeded |
| Host sync process killed before commit, persistent checkout kept | Note survived locally. GitFS refused a dirty remount. A manual Git commit and push recovered the file. | Restarting the loop published the saved file. |
| File held open for 2.25 s between writes | Kept the previous complete note available until close. One new commit. | Published the partial text `Review the ` before the complete note. Two new commits. |
| Twelve separate updates at 250 ms intervals | One final commit after writes stopped. | Two commits during the burst and one final commit. |
| Remote unavailable during save | Local commit, automatic retry on reconnect | Local commit, automatic retry on reconnect |
| Another writer changed the same line during the outage | Created a merge, keeping the local version. The other version was recoverable from the second parent. | Push rejected. The remote version stayed current and the local version remained unpublished. |

For shared memory, give each task or writer a separate record or branch and decide how to reconcile contradictory facts. With GitFS, local-wins conflict resolution can change an answer without review. The script needs monitoring for repeated push failures. Neither design guarantees that intermediate edits represent valid knowledge. The tests kill processes while preserving local storage. Losing the entire machine or an ephemeral volume before a push is a different failure.

## Reproduction and limits

The [runner](run) requires a disposable Linux host with root for chroot, private namespaces and bind mounts. Bastion used Ubuntu 24.04.2 on ext4, Linux 6.8.0-60-generic, Ryzen 5 3600, 62 GiB RAM, FUSE 3.14.0, Git 2.43.0, rustc 1.75.0 with static libc support, and the published package `2.2.0-1~ppa81~ubuntu24.04`. No development build is required.

```sh
cd benchmarks/memory
sudo ./run demo
sudo ./run handoff > handoff.csv
sudo ./run flush > flush.csv
sudo ./run search > search.csv
sudo ./run probes > probes.csv
sudo ./run idle > idle.csv
```

The runner uses only new disposable repositories and prints its temporary directory on stderr. It stops services and unmounts views, leaving the working copies, bare repositories and logs available for inspection. No credentials or external remotes are needed.

- [lab.rs](lab.rs) alternates implementation order and varies writer delay and reader startup lead between trials. Round zero is the warmup. Setup measures starting both endpoints including bind mounts, excluding the deliberate lead and compilation.
- The two endpoints in each case share a local bare remote. Scripts use the same repository layout and independent clones. GitFS uses one-second merge, active fetch and idle fetch settings in the background test. Each trial starts from the same seed. The script has no conflict resolver or automatic merge.
- The handoff clock starts at the writer’s close acknowledgement. It includes killing that process. The host observes the remote ref and the reader file at 5 ms intervals in automatic mode, then verifies both bytes and a fresh reader’s output. Explicit mode observes completion after each synchronous call. The host checks the old note through GitFS history or Git and checks the final remote after stopping both endpoints.
- Reads include starting a fresh chroot process per request. Both views stay mounted, with alternating layout order and warm OS caches. Host load was uncontrolled. The idle test samples CPU ticks from `/proc`, without measuring storage or network costs at scale.
- The script assumes one writer in a dedicated checkout. Use atomic saves and avoid putting secrets, transient drafts or unrelated output under a directory that is committed automatically. The prototype does not implement approval, retention, access policy or semantic memory search.
