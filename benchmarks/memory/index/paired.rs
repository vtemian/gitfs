//! Compare two persistent copies of src/search.rs. The ordinary checkout
//! has a query-only Unix socket and an explicit post-pull notification.
use super::*;

struct Companion {
    child: Child,
    replies: BufReader<std::process::ChildStdout>,
}

impl Companion {
    fn start(host: &Host, binary: &str) -> Self {
        let mut child = Command::new(binary)
            .current_dir(&host.dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let replies = BufReader::new(child.stdout.take().unwrap());
        let mut server = Self { child, replies };
        server.expect("ready");
        server
    }

    fn expect(&mut self, message: &str) {
        let mut line = String::new();
        self.replies.read_line(&mut line).unwrap();
        assert_eq!(line.trim(), message);
    }

    fn pulled(&mut self) {
        writeln!(self.child.stdin.as_mut().unwrap(), "pulled").unwrap();
        self.expect("updated");
    }
}

impl Drop for Companion {
    fn drop(&mut self) {
        self.child.stdin.take();
        let success = self.child.wait().unwrap().success();
        if !std::thread::panicking() {
            assert!(success);
        }
    }
}

fn sync(host: &Host, companion: &mut Companion, binary: &str) -> f64 {
    let start = Instant::now();
    if host.fuse {
        check(
            Command::new(binary)
                .args(["sync", "--wait"])
                .arg(host.dir.join("mnt")),
        );
    } else {
        host.flush("reader");
        companion.pulled();
    }
    elapsed(start)
}

fn resident(host: &Host, task: &str, q: &str, hits: &[String]) -> f64 {
    let out = host.agent(task).args([q, "100"]).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let line = String::from_utf8(out.stdout).unwrap();
    let (ns, result) = line.split_once('\n').unwrap();
    assert_eq!(result, json(hits));
    ns.parse::<u64>().unwrap() as f64 / 100.0 / 1e6
}

fn verify(host: &Host, remote: &Path) {
    assert_eq!(
        git(&host.dir.join("repo"), &["rev-parse", "HEAD"]),
        git(remote, &["rev-parse", "main"])
    );
    git(remote, &["fsck", "--full"]);
}

fn single_options() -> String {
    format!("{OPT},singlethread")
}

pub(crate) fn run(root: &Path, binary: &str, helper: &str, expected: &[String]) {
    let options = if env::var("INDEX_SINGLE").as_deref() == Ok("1") {
        single_options()
    } else {
        OPT.to_string()
    };
    let mut order = [("gitfs", "indexed"), ("git", "socket")];
    if env::var_os("INDEX_REVERSE").is_some() {
        order.reverse();
    }
    println!("phase,round,engine,query,ms,hits,sync_ms,rss_delta_kib");
    for round in 0..=12 {
        let repo = remote(root, &format!("fresh-{round}"));
        let start = Instant::now();
        let mut plain = Host::start(&repo, "plain", false, true);
        let mut service = Companion::start(&plain, helper);
        let mut mounted = Host::start_with(&repo, "fuse", Some(binary), true, &options);
        let reader = |name: &str| if name == "gitfs" { &mounted } else { &plain };
        for (engine, task) in order {
            let host = reader(engine);
            let process = if host.fuse {
                &host.child
            } else {
                &service.child
            };
            let before = rss_process(process);
            let ms = query(host, task, QUERY, expected);
            let delta = rss_process(process) as i64 - before as i64;
            println!(
                "fresh,{round},{engine},payments,{ms:.6},{},,{delta}",
                expected.len()
            );
        }

        // A shared bare remote gives both readers the identical commit ID.
        publish_note(&repo);
        let mut changed = expected.to_vec();
        changed.insert(0, "case-0000".into());
        for phase in ["edit", "rename"] {
            if phase == "rename" {
                let peer = repo.parent().unwrap().join("peer");
                git(
                    &peer,
                    &[
                        "mv",
                        "memory/archive/case-0000.md",
                        "memory/archive/moved.md",
                    ],
                );
                git(&peer, &["commit", "-qm", "Rename the matching note"]);
                git(&peer, &["push", "-q", "origin", "HEAD:main"]);
                assert!(git(&repo, &["show", "main:memory/archive/moved.md"]).contains(QUERY));
                changed.remove(0);
                changed.push("moved".to_owned());
            }
            for (engine, task) in order {
                let host = reader(engine);
                let sync_ms = sync(host, &mut service, binary);
                let ms = query(host, task, QUERY, &changed);
                println!(
                    "{phase},{round},{engine},payments,{ms:.6},{},{sync_ms:.6},",
                    changed.len()
                );
                let ms = query(host, task, QUERY, &changed);
                println!(
                    "{phase}-repeat,{round},{engine},payments,{ms:.6},{},,",
                    changed.len()
                );
                verify(host, &repo);
            }
        }
        // No automatic poll should land between publishing and explicit sync.
        assert!(start.elapsed() < Duration::from_secs(60));
        drop(service);
        mounted.stop();
        plain.stop();
        order.reverse();
    }

    let repo = remote(root, "warm");
    let mut plain = Host::start(&repo, "plain", false, true);
    let service = Companion::start(&plain, helper);
    let mut mounted = Host::start_with(&repo, "fuse", Some(binary), true, &options);
    let archive = root.join("seed/memory/archive");
    let mut files = Vec::new();
    for i in 0..1000 {
        let name = format!("case-{i:04}");
        files.push((
            name.clone(),
            fs::read_to_string(archive.join(format!("{name}.md"))).unwrap(),
        ));
    }
    let cases = [
        ("payments", QUERY),
        ("single", "case-0724"),
        ("miss", "void payment"),
        ("short", "17"),
        ("many", "close after retry"),
    ]
    .map(|(label, q)| {
        let hits: Vec<_> = files
            .iter()
            .filter(|(_, body)| body.contains(q))
            .map(|(name, _)| name.clone())
            .collect();
        (label, q, hits)
    });
    for round in 0..=48 {
        for step in 0..cases.len() {
            let (label, q, hits) = &cases[(round + step) % cases.len()];
            for (engine, task) in order {
                let host = if engine == "gitfs" { &mounted } else { &plain };
                let ms = query(host, task, q, hits);
                println!("warm,{round},{engine},{label},{ms:.6},{},,", hits.len());
            }
        }
        order.reverse();
    }
    for round in 0..=24 {
        for (engine, task) in order {
            let host = if engine == "gitfs" { &mounted } else { &plain };
            let ms = resident(
                host,
                if host.fuse { "adaptive" } else { task },
                QUERY,
                expected,
            );
            println!(
                "resident,{round},{engine},payments,{ms:.6},{},,",
                expected.len()
            );
        }
        order.reverse();
    }
    verify(&plain, &repo);
    verify(&mounted, &repo);
    drop(service);
    mounted.stop();
    plain.stop();
}

// Within a run, the fixed-size path and fd controls share the candidate
// mount. The old binary gets its own independent mount of the same commit.
pub(crate) fn profile(
    root: &Path,
    before: &str,
    after: &str,
    helper: &str,
    expected: &[String],
    dispatch: bool,
) {
    let repo = remote(root, "resident");
    let mut plain = Host::start(&repo, "plain", false, true);
    let service = Companion::start(&plain, helper);
    let mut old = Host::start_with(&repo, "previous", Some(before), true, OPT);
    let mut new = Host::start_with(&repo, "candidate", Some(after), true, OPT);
    let mut serial =
        dispatch.then(|| Host::start_with(&repo, "single", Some(after), true, &single_options()));
    println!("case,round,reader,requests,elapsed_ns");
    let ids: Vec<_> = (0..100).map(|i| format!("case-{i:04}")).collect();
    let many: Vec<_> = (0..1000)
        .filter(|i| i % 100 != 17)
        .map(|i| format!("case-{i:04}"))
        .collect();
    for (case, queries, wanted) in [
        ("payments", vec![QUERY.to_string()], json(expected)),
        (
            "distinct",
            ids.clone(),
            ids.iter()
                .map(|id| json(std::slice::from_ref(id)))
                .collect(),
        ),
        ("many", vec!["close after retry".into()], json(&many)),
        (
            "alternating",
            vec![QUERY.into(), "close after retry".into()],
            json(expected) + &json(&many),
        ),
    ] {
        let mut readers = vec![
            ("git", &plain, "socket"),
            ("previous", &old, "indexed"),
            ("path64k", &new, "indexed"),
            ("fd64k", &new, "fd64k"),
            ("adaptive", &new, "adaptive"),
        ];
        let small = matches!(case, "payments" | "distinct");
        if let Some(single) = &serial {
            readers = vec![
                ("git", &plain, "socket"),
                ("previous", &old, "adaptive"),
                ("default", &new, "adaptive"),
                ("single", single, "adaptive"),
            ];
        } else if small {
            readers.push(("path4k", &new, "path4k"));
        }
        if env::var_os("INDEX_REVERSE").is_some() {
            readers.reverse();
        }
        let n = readers.len();
        let rounds = if small { 36 } else { 10 };
        for round in 0..=rounds {
            for j in 0..n {
                let step = if (round / n) % 2 == 0 { j } else { n - j };
                let (name, host, task) = readers[(round + step) % n];
                let out = host
                    .agent(task)
                    .arg(&queries[0])
                    .arg("100")
                    .args(&queries[1..])
                    .output()
                    .unwrap();
                assert!(out.status.success(), "{out:?}");
                let line = String::from_utf8(out.stdout).unwrap();
                let (ns, result) = line.split_once('\n').unwrap();
                assert_eq!(result, wanted);
                println!("{case},{round},{name},100,{}", ns.parse::<u64>().unwrap());
            }
        }
    }
    drop(service);
    if let Some(single) = &mut serial {
        let mut readers = [("previous", &old), ("default", &new), ("single", &*single)];
        if env::var_os("INDEX_REVERSE").is_some() {
            readers.reverse();
        }
        for round in 0..=18 {
            for (name, host) in readers {
                let out = host
                    .agent("parallel")
                    .args([QUERY, "500", &json(expected)])
                    .output()
                    .unwrap();
                assert!(out.status.success(), "{out:?}");
                let ns: u64 = String::from_utf8(out.stdout)
                    .unwrap()
                    .trim()
                    .parse()
                    .unwrap();
                println!("parallel,{round},{name},2000,{ns}");
            }
            readers.rotate_left(1);
        }
        verify(single, &repo);
        single.stop();
    }
    for reader in [&mut plain, &mut old, &mut new] {
        verify(reader, &repo);
        reader.stop();
    }
}
