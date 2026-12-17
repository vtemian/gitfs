//! File-only agent. Run inside a root containing the static binary and /memory.
use std::{
    env, fs,
    io::{self, Read, Write},
    thread,
    time::{Duration, Instant},
};

// Use the production reader even in the dependency-free static agent.
// Linux x86-64 errno.h and sys/xattr.h.
const ERANGE: i32 = 34;
const MAX_RESULT: usize = 65536;
extern "C" {
    fn fgetxattr(
        fd: i32,
        name: *const std::ffi::c_char,
        value: *mut std::ffi::c_void,
        size: usize,
    ) -> isize;
}
#[path = "../../src/search/reader.rs"]
mod reader;

fn main() {
    assert!(!std::path::Path::new("/memory/.git").exists());
    let args: Vec<_> = env::args().skip(1).collect();
    let style = fs::read_to_string("/memory/preferences.md").unwrap();
    let task = "/memory/next.md";
    match args[0].as_str() {
        "recall" => println!(
            "{} | {}",
            style.trim(),
            fs::read_to_string(task).unwrap().trim()
        ),
        "remember" | "park" => {
            // Publish one complete record with an atomic rename.
            fs::write("/memory/.draft", format!("{}\n", args[1])).unwrap();
            fs::rename("/memory/.draft", task).unwrap();
            if args[0] == "park" {
                println!("closed");
                io::stdout().flush().unwrap();
                thread::sleep(Duration::from_secs(30));
            }
        }
        "parallel" => {
            // One open directory per reader. Exclude priming and thread
            // startup, include the final join in elapsed wall time.
            let attr = std::ffi::CString::new(format!("user.gitfs.search.{}", args[1])).unwrap();
            let count: usize = args[2].parse().unwrap();
            let expected = args[3].as_bytes();
            let start = std::sync::Barrier::new(5);
            let readers: Vec<_> = (0..4)
                .map(|_| {
                    let mut r = reader::Reader::new(fs::File::open("/memory/archive").unwrap());
                    assert_eq!(r.read(&attr).unwrap(), expected);
                    r
                })
                .collect();
            let elapsed = thread::scope(|scope| {
                let mut threads = Vec::new();
                let (attr, start) = (&attr, &start);
                for mut r in readers {
                    threads.push(scope.spawn(move || {
                        start.wait();
                        for _ in 0..count {
                            assert_eq!(r.read(attr).unwrap(), expected);
                        }
                    }));
                }
                let now = Instant::now();
                start.wait();
                for t in threads {
                    t.join().unwrap();
                }
                now.elapsed()
            });
            println!("{}", elapsed.as_nanos());
        }
        "indexed" | "socket" | "adaptive" | "path4k" | "fd64k" => {
            use std::{
                ffi::{c_char, c_void, CString},
                os::fd::AsRawFd,
                os::unix::net::UnixStream,
            };
            extern "C" {
                fn getxattr(
                    path: *const c_char,
                    name: *const c_char,
                    value: *mut c_void,
                    size: usize,
                ) -> isize;
            }
            let count: usize = args.get(2).map(|s| s.parse().unwrap()).unwrap_or(1);
            let path = CString::new("/memory/archive").unwrap();
            let mut socket =
                (args[0] == "socket").then(|| UnixStream::connect("/index.sock").unwrap());
            let mut active = (args[0] == "adaptive")
                .then(|| reader::Reader::new(fs::File::open("/memory/archive").unwrap()));
            let fd = (args[0] == "fd64k").then(|| fs::File::open("/memory/archive").unwrap());
            let mut buf = vec![
                0u8;
                if args[0] == "path4k" {
                    4096
                } else {
                    MAX_RESULT
                }
            ];
            let mut fetch = |attr: &CString, request: &[u8]| {
                if let Some(stream) = socket.as_mut() {
                    stream.write_all(request).unwrap();
                    let mut size = [0; 4];
                    stream.read_exact(&mut size).unwrap();
                    let n = u32::from_le_bytes(size) as usize;
                    stream.read_exact(&mut buf[..n]).unwrap();
                    buf[..n].to_vec()
                } else if let Some(client) = active.as_mut() {
                    client.read(attr).unwrap().to_vec()
                } else {
                    let n = unsafe {
                        let out = buf.as_mut_ptr().cast();
                        if let Some(dir) = &fd {
                            fgetxattr(dir.as_raw_fd(), attr.as_ptr(), out, buf.len())
                        } else {
                            getxattr(path.as_ptr(), attr.as_ptr(), out, buf.len())
                        }
                    };
                    assert!(n >= 0, "{}", io::Error::last_os_error());
                    buf[..n as usize].to_vec()
                }
            };
            // Prime all requests and validate their answers outside the
            // timer. The caller checks every primed answer against the seed.
            let prepare = |q: &str| {
                let attr = CString::new(format!("user.gitfs.search.{q}")).unwrap();
                let mut request = vec![u8::try_from(q.len()).unwrap()];
                request.extend_from_slice(q.as_bytes());
                (attr, request)
            };
            let mut queries = vec![prepare(&args[1])];
            queries.extend(args.iter().skip(3).map(|q| prepare(q)));
            let answers: Vec<_> = queries.iter().map(|(attr, req)| fetch(attr, req)).collect();
            if count > 1 {
                let start = Instant::now();
                for i in 0..count {
                    let j = i % queries.len();
                    assert_eq!(fetch(&queries[j].0, &queries[j].1), answers[j]);
                }
                println!("{}", start.elapsed().as_nanos());
            }
            let mut output = io::stdout().lock();
            for answer in answers {
                output.write_all(&answer).unwrap();
            }
        }
        "ledger" => {
            let text = fs::read_to_string("/memory/archive.tsv").unwrap();
            let hits: Vec<_> = text
                .lines()
                .filter(|l| l.contains(&args[1]))
                .map(|line| line.split_once('\t').unwrap().0)
                .collect();
            println!("{} {}", text.len(), hits.join(","));
        }
        "list" => {
            let mut names: Vec<_> = fs::read_dir("/memory/archive")
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            println!("{}", names.join(","));
        }
        "profile" => {
            // Time one enumeration and then open exactly the paths it returned.
            // Warm up using the normal interleaved search before measuring.
            let start = Instant::now();
            let paths: Vec<_> = fs::read_dir("/memory/archive")
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .collect();
            let list = start.elapsed();
            let mut hits = Vec::new();
            let mut bytes = 0;
            let read = Instant::now();
            for path in &paths {
                let text = fs::read_to_string(path).unwrap();
                bytes += text.len();
                if text.contains(&args[1]) {
                    hits.push(path.file_stem().unwrap().to_str().unwrap());
                }
            }
            hits.sort();
            let io = read.elapsed();
            // Independent fixed-order pass to locate the cost inside the
            // file loop. Its clock reads never enter the original search.
            let mut paths: Vec<_> = paths.iter().collect();
            paths.sort_unstable();
            assert_eq!(paths.len(), 1000);
            let mut totals = [Duration::ZERO; 4];
            let mut buf = [0; 1024];
            for (i, path) in paths.iter().enumerate() {
                let id = format!("case-{i:04}");
                assert_eq!(
                    path.file_name().unwrap().to_str().unwrap(),
                    format!("{id}.md")
                );
                let begin = Instant::now();
                let mut file = fs::File::open(path).unwrap();
                let opened = Instant::now();
                let size = file.metadata().unwrap().len();
                let stat = Instant::now();
                file.read_exact(&mut buf).unwrap();
                let read = Instant::now();
                drop(file);
                let closed = Instant::now();
                totals[0] += opened - begin;
                totals[1] += stat - opened;
                totals[2] += read - stat;
                totals[3] += closed - read;
                assert_eq!(size, 1024);
                let decision = if i % 100 == 17 {
                    "escalate to payments"
                } else {
                    "close after retry"
                };
                let body = format!("# {id}\nDecision: {decision}\n");
                assert_eq!(buf.as_slice(), format!("{body:1023}\n").as_bytes());
            }
            for d in [list, io].into_iter().chain(totals) {
                print!("{} ", d.as_nanos());
            }
            println!("{} {}", bytes, hits.join(","));
        }
        "search" => {
            let mut hits = Vec::new();
            let mut bytes = 0;
            for entry in fs::read_dir("/memory/archive").unwrap() {
                let path = entry.unwrap().path();
                let text = fs::read_to_string(&path).unwrap();
                bytes += text.len();
                if text.contains(&args[1]) {
                    hits.push(path.file_stem().unwrap().to_str().unwrap().to_string());
                }
            }
            hits.sort();
            println!("{bytes} {}", hits.join(","));
        }
        "stream" => {
            let mut file = fs::File::create(task).unwrap();
            file.write_all(b"Review the ").unwrap();
            println!("open");
            io::stdout().flush().unwrap();
            // The runner releases this writer after two sync periods.
            io::stdin().read_line(&mut String::new()).unwrap();
            file.write_all(b"checkout flow\n").unwrap();
        }
        _ => panic!("unknown task"),
    }
}
