//! Paired writable Linux mounts of the same memory archive.
//! Keep the search on the critical path immediately after the indexed save.
use super::*;
use std::ffi::{c_long, CString};

const ERANGE: i32 = 34;
const MAX_RESULT: usize = 65536;
extern "C" {
    fn clock_getcpuclockid(pid: i32, clock: *mut i32) -> i32;
    fn clock_gettime(clock: i32, time: *mut Timespec) -> i32;
    fn fgetxattr(
        fd: i32,
        name: *const std::ffi::c_char,
        value: *mut std::ffi::c_void,
        size: usize,
    ) -> isize;
}
#[path = "../../../src/search/reader.rs"]
mod reader;

// Linux process clock. Sample all daemon threads, excluding the client,
// outside the elapsed time measurements.
#[repr(C)]
struct Timespec {
    sec: c_long,
    nsec: c_long,
}

struct Clock(i32);

impl Clock {
    fn for_host(host: &Host) -> Self {
        let mut clock = 0;
        assert_eq!(
            unsafe { clock_getcpuclockid(host.child.id() as i32, &mut clock) },
            0
        );
        Self(clock)
    }

    fn now(&self) -> i64 {
        let mut ts = Timespec { sec: 0, nsec: 0 };
        assert_eq!(unsafe { clock_gettime(self.0, &mut ts) }, 0);
        ts.sec as i64 * 1_000_000_000 + ts.nsec as i64
    }

    fn measure(&self, op: impl FnOnce() -> u128) -> (u128, i64) {
        let start = self.now();
        let wall = op();
        (wall, self.now() - start)
    }
}

const CASES: [&str; 7] = [
    "rewrite", "rename", "same10", "batch10", "batch100", "stdin", "single",
];

fn attr(q: &str) -> CString {
    CString::new(format!("user.gitfs.search.{q}")).unwrap()
}

fn read(client: &mut reader::Reader, q: &CString, expected: &str) -> u128 {
    let start = Instant::now();
    let result = client.read(q).unwrap();
    let ns = start.elapsed().as_nanos();
    assert_eq!(result, expected.as_bytes());
    ns
}

struct Changes {
    writes: Vec<(PathBuf, String)>,
    rename: bool,
    token: String,
    matches: String,
}

impl Changes {
    fn new(case: &str, serial: usize) -> Self {
        let count = match case {
            "batch10" | "same10" => 10,
            "batch100" => 100,
            _ => 1,
        };
        // Leave the ten matches in the seed untouched. Only case-0000
        // alternates membership, so every stale answer fails a check.
        let token = format!("revision-{serial:06}.");
        let mut writes = Vec::new();
        let mut ids = Vec::new();
        for (i, n) in (0..).filter(|n| n % 100 != 17).take(count).enumerate() {
            let id = format!("case-{:04}", if case == "same10" { 0 } else { n });
            let decision = if (n == 0 || case == "same10") && serial % 2 == 1 {
                QUERY
            } else {
                "close after retry"
            };
            let body = format!("# {id}\nDecision: {decision}\n{token}{i}\n");
            let path = if case == "rename" {
                PathBuf::from(".draft")
            } else {
                PathBuf::from(format!("{id}.md"))
            };
            writes.push((path, format!("{body:1023}\n")));
            ids.push(id);
        }
        ids.dedup();
        Self {
            writes,
            rename: case == "rename",
            token,
            matches: json(&ids),
        }
    }

    fn save(&self, dir: &Path) -> u128 {
        let start = Instant::now();
        for (name, body) in &self.writes {
            fs::write(dir.join(name), body).unwrap();
        }
        if self.rename {
            fs::rename(dir.join(".draft"), dir.join("case-0000.md")).unwrap();
        }
        start.elapsed().as_nanos()
    }
}

fn measure(pair: usize, binary: &str, hosts: &[(Host, PathBuf); 2], initial: &[String]) {
    let [base, indexed] = hosts.each_ref().map(|(h, _)| Clock::for_host(h));
    let [plain, dir] = hosts.each_ref().map(|(h, _)| h.view.join("archive"));
    let dir = dir.as_path();
    let mut raw = reader::Reader::new(File::open(dir).unwrap());
    let query = attr(QUERY);
    let mut extra = initial.to_vec();
    extra.insert(0, "case-0000".to_string());
    let answers = [json(initial), json(&extra)];
    let (cold, cold_cpu) = indexed.measure(|| read(&mut raw, &query, &answers[0]));
    let build = format!("{cold},{cold_cpu}");

    let command = || {
        let mut cmd = Command::new(binary);
        cmd.arg("search");
        cmd
    };
    let mut stream = command()
        .arg("--stdin")
        .arg(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = stream.stdin.take().unwrap();
    let mut output = BufReader::new(stream.stdout.take().unwrap());
    let mut line = String::new();
    let mut cli = |case: &str, expected: &str| {
        line.clear();
        let start = Instant::now();
        if case == "stdin" {
            writeln!(input, "{QUERY}").unwrap();
            output.read_line(&mut line).unwrap();
        } else {
            let out = command().arg(dir).arg(QUERY).output().unwrap();
            assert!(out.status.success(), "{out:?}");
            line = String::from_utf8(out.stdout).unwrap();
        }
        let ns = start.elapsed().as_nanos();
        assert_eq!(line.strip_suffix('\n'), Some(expected));
        ns
    };
    cli("stdin", &answers[0]);

    for round in 0..=20 {
        for (step, case) in CASES.iter().enumerate() {
            let serial = round * CASES.len() + step + 1;
            let edits = Changes::new(case, serial);
            let expected = &answers[serial % 2];
            let mut search = |client: &mut reader::Reader| match *case {
                "stdin" | "single" => cli(case, expected),
                _ => read(client, &query, expected),
            };
            let off_first = (serial + pair) % 2 == 0;
            let control = || base.measure(|| edits.save(&plain));
            let before = off_first.then(control);
            let (on, on_cpu) = indexed.measure(|| edits.save(dir));
            let (first, first_cpu) = indexed.measure(|| search(&mut raw));
            let repeat = search(&mut raw);
            // Four distinct requests evict the answer. Check all touched
            // names and measure the same query without any pending changes.
            read(&mut raw, &attr(&edits.token), &edits.matches);
            for miss in ["absent-a", "absent-b", "absent-c"] {
                read(&mut raw, &attr(miss), "[]");
            }
            let (uncached, uncached_cpu) = indexed.measure(|| search(&mut raw));
            let (off, off_cpu) = before.unwrap_or_else(control);
            let build = if serial == 1 { build.as_str() } else { "," };
            println!(
                "{pair},{round},{case},{off_first},{off},{on},{first},{repeat},{uncached},\
                 {off_cpu},{on_cpu},{first_cpu},{uncached_cpu},{build}"
            );
        }
    }
    drop(input);
    assert!(stream.wait().unwrap().success());
}

pub(crate) fn run(root: &Path, binary: &str, expected: &[String]) {
    env::set_var("INTERVAL", "300");
    // A configured but unqueried mount keeps FUSE getxattr enabled without
    // building an index. This separates protocol cost from dirty tracking.
    let control = match env::var("WRITABLE_CONTROL").as_deref() {
        Err(env::VarError::NotPresent) | Ok("off") => "",
        Ok("cold") => OPT,
        _ => panic!("WRITABLE_CONTROL must be off or cold"),
    };
    // Count requests in a separate run. Debug logging changes the timings.
    let debug = if env::var("WRITABLE_TRACE").as_deref() == Ok("1") {
        ",debug=true"
    } else {
        ""
    };
    println!(
        "pair,round,case,off_first,off_ns,on_ns,first_ns,repeat_ns,uncached_ns,\
              off_cpu_ns,on_cpu_ns,first_cpu_ns,uncached_cpu_ns,cold_ns,cold_cpu_ns"
    );
    let pairs = env::var("WRITABLE_PAIRS").map_or(12, |s| s.parse::<usize>().unwrap());
    assert!(pairs > 0);
    for pair in 1..=pairs {
        let mut order = [(control, "plain"), (OPT, "indexed")];
        if pair % 2 == 0 {
            order.reverse();
        }
        let mut hosts = order.map(|(opts, name)| {
            let repo = remote(root, &format!("write-{pair}-{name}"));
            let host =
                Host::start_with(&repo, name, Some(binary), false, &format!("{opts}{debug}"));
            (host, repo)
        });
        if pair % 2 == 0 {
            hosts.reverse();
        }
        measure(pair, binary, &hosts, expected);
        let trees = hosts.map(|(mut host, repo)| {
            let checkout = host.dir.join("repo");
            let seed = git(&root.join("seed"), &["rev-parse", "HEAD"]);
            assert_eq!(git(&checkout, &["rev-parse", "HEAD"]), seed);
            host.stop();
            assert_eq!(git(&repo, &["rev-parse", "main^"]), seed);
            assert_eq!(
                git(&repo, &["rev-parse", "main"]),
                git(&checkout, &["rev-parse", "HEAD"])
            );
            git(&repo, &["fsck", "--full"]);
            git(&repo, &["rev-parse", "main^{tree}"])
        });
        assert_eq!(trees[0], trees[1]);
    }
}
