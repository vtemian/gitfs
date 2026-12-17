//! File-only agent. Run inside a root containing the static binary and /memory.
use std::{
    env, fs,
    io::{self, Read, Write},
    thread,
    time::{Duration, Instant},
};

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
        "indexed" | "socket" => {
            use std::{
                ffi::{c_char, c_void, CString},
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
            let attr = CString::new(format!("user.gitfs.search.{}", args[1])).unwrap();
            let mut request = vec![u8::try_from(args[1].len()).unwrap()];
            request.extend_from_slice(args[1].as_bytes());
            let mut socket =
                (args[0] == "socket").then(|| UnixStream::connect("/index.sock").unwrap());
            let mut buf = vec![0u8; 65536];
            let mut fetch = || {
                if let Some(stream) = socket.as_mut() {
                    stream.write_all(&request).unwrap();
                    let mut size = [0; 4];
                    stream.read_exact(&mut size).unwrap();
                    let n = u32::from_le_bytes(size) as usize;
                    stream.read_exact(&mut buf[..n]).unwrap();
                    buf[..n].to_vec()
                } else {
                    let n = unsafe {
                        getxattr(
                            path.as_ptr(),
                            attr.as_ptr(),
                            buf.as_mut_ptr().cast(),
                            buf.len(),
                        )
                    };
                    assert!(n >= 0, "{}", io::Error::last_os_error());
                    buf[..n as usize].to_vec()
                }
            };
            let first = fetch();
            if count > 1 {
                // Both transports are ready. Time only repeated requests,
                // using identical response checks on every iteration.
                let start = Instant::now();
                for _ in 0..count {
                    assert_eq!(fetch(), first);
                }
                println!("{}", start.elapsed().as_nanos());
            }
            io::stdout().write_all(&first).unwrap();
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
