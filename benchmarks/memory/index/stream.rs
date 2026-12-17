//! Run against a warm, indexed memory/archive from the unmodified lab seed.
//! Include parent/child pipe I/O, command parsing and JSON output validation.
use std::{
    env,
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    time::Instant,
};

fn main() {
    let args: Vec<_> = env::args().skip(1).collect();
    assert_eq!(args.len(), 2, "usage: stream GITFS INDEXED_DIRECTORY");
    let command = || {
        let mut cmd = Command::new(&args[0]);
        cmd.args(["search", &args[1]]);
        cmd
    };
    let mut child = command()
        .arg("--stdin")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let query = "escalate to payments";
    let hits = (17..1000)
        .step_by(100)
        .map(|i| format!("\"case-{i:04}.md\""))
        .collect::<Vec<_>>()
        .join(",");
    let expected = format!("[{hits}]\n");
    let mut line = String::new();
    let mut stream = || {
        writeln!(input, "{query}").unwrap();
        line.clear();
        output.read_line(&mut line).unwrap();
        assert_eq!(line, expected);
    };
    stream();
    println!("round,mode,requests,elapsed_ns");
    let mut order = ["single", "stream"];
    for round in 0..=24 {
        for mode in order {
            let start = Instant::now();
            for _ in 0..20 {
                if mode == "stream" {
                    stream();
                } else {
                    let out = command().arg(query).output().unwrap();
                    assert!(out.status.success());
                    assert_eq!(out.stdout, expected.as_bytes());
                }
            }
            println!("{round},{mode},20,{}", start.elapsed().as_nanos());
        }
        order.reverse();
    }
    drop(input);
    assert!(child.wait().unwrap().success());
}
