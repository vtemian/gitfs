//! Single-threaded index costs, separate from FUSE and socket wall time.
//! Compile with the same source and dependencies as git-index-host.
#![allow(dead_code)]
#[path = "src/cache.rs"]
mod cache;
#[path = "src/config.rs"]
mod config;
#[path = "src/diagnostic.rs"]
mod diagnostic;
#[path = "src/lfs.rs"]
mod lfs;
#[path = "src"]
mod sources {
    pub mod search;
}
pub use sources::search;

mod fs {
    pub fn errno(code: i32) -> std::io::Error {
        std::io::Error::from_raw_os_error(code)
    }
}

use std::{hint::black_box, time::Duration};

fn cpu() -> Duration {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) },
        0
    );
    Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
}

fn main() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut docs = Vec::new();
    for i in 0..1000 {
        let id = format!("case-{i:04}");
        let decision = if i % 100 == 17 {
            "escalate to payments"
        } else {
            "close after retry"
        };
        let body = format!("# {id}\nDecision: {decision}\n");
        let text = format!("{body:1023}\n");
        let name = format!("{id}.md");
        std::fs::write(dir.join(&name), &text).unwrap();
        docs.push((name, text));
    }
    let many = "close after retry";
    let cases = [
        ("ten", vec!["escalate to payments".to_string()], 10000),
        (
            "distinct",
            (0..100).map(|i| format!("case-{i:04}")).collect(),
            10000,
        ),
        ("many", vec![many.to_string()], 500),
        (
            "broad",
            (5..=many.len()).map(|i| many[..i].to_string()).collect(),
            520,
        ),
        ("short", (10..30).map(|i| i.to_string()).collect(), 200),
        (
            "miss",
            (0..100).map(|i| format!("case-{i:04}-")).collect(),
            10000,
        ),
    ]
    .map(|(case, queries, count)| {
        let answers: Vec<_> = queries
            .iter()
            .map(|q| {
                let hits: Vec<_> = docs
                    .iter()
                    .filter(|(_, s)| s.contains(q))
                    .map(|(n, _)| n)
                    .collect();
                serde_json::to_vec(&hits).unwrap()
            })
            .collect();
        (case, queries, answers, count)
    });
    println!("case,round,requests,cpu_ns");
    #[allow(unused_mut)]
    let mut index = search::Index::build(dir, true, None).unwrap();
    for round in 0..=12 {
        for step in 0..cases.len() {
            let (case, queries, answers, count) = &cases[(step + round) % cases.len()];
            let start = cpu();
            for i in 0..*count {
                let j = i % queries.len();
                let result = index.query(black_box(&queries[j])).unwrap();
                assert_eq!(&result[..], answers[j].as_slice());
            }
            println!("{case},{round},{count},{}", (cpu() - start).as_nanos());
        }
    }
}
