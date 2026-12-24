# Earlier runs

These runs are kept as collected. The [current results](../../README.md) replace them. Each directory name carries the suite commit that produced it.

| Directory | What it holds | Why it was replaced |
|---|---|---|
| `linux-spark-14adfba` | Five repetitions of every scenario on the DGX Spark | The concurrent scenario declared replicas converged once their branch tips matched. A batching store could still hold an uncommitted save, so some journals were checked too early. The host also ran unrelated builds, with a load average between 18 and 52 on 20 cores |
| `linux-spark-302bc8e-concurrent` | The concurrent scenario again, with convergence checked against the published files | The Git watcher still rebased with `--autostash` in a checkout that agents were writing to. It lost one journal line in 2 of 10 runs. In one further failing run the line never reached a commit, and in another it was left in a Git stash |
| `macos-fskit-14adfba-interrupted` | The first FSKit run, which stopped in its fifth scenario | The Mac's disk filled up during seeding. Other work on the machine had left about 0.5 GiB free |
| `macos-fskit-b543938-low-disk` | Three complete FSKit repetitions | The disk stayed between 0.3 and 2.5 GiB free. Four of six four-agent cases ended with a stopped mount |
| `macos-fskit-302bc8e` | Three complete FSKit repetitions with 78 GiB free | Collected before the save path stopped probing the parent directory. One of six four-agent cases ended with a stopped mount |
| `linux-spark-fb3f9b7` | Five repetitions of every scenario with the merging watcher | Git CPU was summed from a counter shared by all agent threads, so concurrent `git-save` CPU was overstated. GitFS polled an idle remote every 30 minutes while the watcher polled every two seconds |
| `macos-fskit-fb3f9b7` | Three complete FSKit repetitions | The same idle polling difference. The Mac's load average was between 164 and 189 on 10 cores |

The low-disk CSV had four error messages with absolute temporary paths. Their prefix is now `<work>`. Nothing else was edited.

Later commits changed five things that affect measurements: the convergence test, the watcher's merge strategy, a directory probe that was timed as part of every save, per-thread CPU accounting and GitFS idle polling. The single-agent recovery checks gave the same pass counts in every run.
