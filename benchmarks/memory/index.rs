//! Reuse the same archive, chroot and unprivileged static agent as search.
//! No git metadata, CLI, auxiliary service or network in the sandbox.
use super::*;

mod paired;
pub(super) mod writable;
pub(super) use paired::{profile, run as paired};

const QUERY: &str = "escalate to payments";
const OPT: &str = ",search_index=memory/archive";

// The fixture uses only alphanumeric IDs and dashes. Check every returned
// filename including order and duplicates, not just the number of matches.
fn json(ids: &[String]) -> String {
    format!(
        "[{}]",
        ids.iter()
            .map(|id| format!("\"{id}.md\""))
            .collect::<Vec<_>>()
            .join(",")
    )
}

fn query(reader: &Host, task: &str, q: &str, expected: &[String]) -> f64 {
    let start = Instant::now();
    let out = reader.agent(task).arg(q).output().unwrap();
    let ms = elapsed(start);
    assert!(out.status.success(), "{out:?}");
    let target = if matches!(task, "indexed" | "socket") {
        json(expected)
    } else {
        format!("1024000 {}\n", expected.join(","))
    };
    assert_eq!(String::from_utf8(out.stdout).unwrap(), target);
    ms
}

fn rss(host: &Host) -> u64 {
    rss_process(&host.child)
}

fn rss_process(child: &Child) -> u64 {
    let status = fs::read_to_string(format!("/proc/{}/status", child.id())).unwrap();
    status
        .lines()
        .find(|line| line.starts_with("VmRSS:"))
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap()
}

pub(super) fn run(root: &Path, before: &str, after: &str, expected: &[String]) {
    println!("phase,round,engine,query,ms,hits,rss_before_kib,rss_after_kib");
    let mut builds = [("scan", "search", ""), ("index", "indexed", OPT)];
    for round in 0..=12 {
        for (engine, task, opts) in builds {
            let repo = remote(root, &format!("fresh-{round}-{engine}"));
            let mut host = Host::start_with(&repo, "reader", Some(after), true, opts);
            let start = rss(&host);
            let ms = query(&host, task, QUERY, expected);
            println!(
                "fresh,{round},{engine},payments,{ms:.3},{},{start},{}",
                expected.len(),
                rss(&host)
            );
            update_note(&repo, after, &host);
            let mut changed = expected.to_vec();
            changed.insert(0, "case-0000".into());
            let ms = query(&host, task, QUERY, &changed);
            println!(
                "checkout,{round},{engine},payments,{ms:.3},{},,{}",
                changed.len(),
                rss(&host)
            );
            let ms = query(&host, task, QUERY, &changed);
            println!(
                "repeat,{round},{engine},payments,{ms:.3},{},,{}",
                changed.len(),
                rss(&host)
            );
            host.stop();
            git(&repo, &["fsck", "--full"]);
        }
        builds.reverse();
    }

    let mut hosts = [
        ("git", None, "", "search"),
        ("previous", Some(before), "", "search"),
        ("scan", Some(after), "", "search"),
        ("index", Some(after), OPT, "indexed"),
        ("ledger", Some(after), "", "ledger"),
        ("git-ledger", None, "", "ledger"),
    ]
    .map(|(name, bin, opt, task)| {
        let reader = Host::start_with(&remote(root, name), "reader", bin, true, opt);
        (name, reader, task)
    });
    let count = hosts.len();
    for round in 0..=48 {
        for j in 0..count {
            let step = if (round / count) % 2 == 0 {
                j
            } else {
                count - j
            };
            let (name, host, task) = &hosts[(round + step) % count];
            let ms = query(host, task, QUERY, expected);
            println!("warm,{round},{name},payments,{ms:.3},{},,", expected.len());
        }
    }

    // The full CLI runs as the host owner and includes process startup.
    // Time it separately from all sandbox comparisons.
    let dir = hosts[3].1.view.join("archive");
    for round in 0..=24 {
        let start = Instant::now();
        let out = Command::new(after)
            .arg("search")
            .arg(&dir)
            .arg(QUERY)
            .output()
            .unwrap();
        let ms = elapsed(start);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            format!("{}\n", json(expected))
        );
        println!("cli,{round},index,payments,{ms:.3},{},,", expected.len());
    }

    // Different result sizes, a short query and a miss. Compute the oracle
    // directly from the seed files once, outside of timing.
    let archive = root.join("seed/memory/archive");
    let files = (0..1000)
        .map(|id| {
            let name = format!("case-{id:04}");
            let text = fs::read_to_string(archive.join(format!("{name}.md"))).unwrap();
            (name, text)
        })
        .collect::<Vec<_>>();
    let mut readers = [0, 2, 3];
    for round in 0..=12 {
        for (label, q) in [
            ("single", "case-0724"),
            ("miss", "void payment"),
            ("many", "close after retry"),
            ("short", "17"),
        ] {
            let hits = files
                .iter()
                .filter(|(_, body)| body.contains(q))
                .map(|(name, _)| name.clone())
                .collect::<Vec<_>>();
            for idx in readers {
                let (name, host, task) = &hosts[idx];
                let ms = query(host, task, q, &hits);
                println!("varied,{round},{name},{label},{ms:.3},{},,", hits.len());
            }
            readers.rotate_left(1);
        }
        readers.reverse();
    }
    for (name, host, _) in &mut hosts {
        host.stop();
        git(&root.join(*name).join("remote.git"), &["fsck", "--full"]);
    }
}
