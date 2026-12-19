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

// Replay truncate + write notifications with the metadata already available
// to Filesystem::track_change. The control runs the same clock and loop.
fn notify<const TRACK: bool>(index: &mut search::Index, files: &[std::fs::Metadata]) -> u128 {
    let start = cpu();
    for file in files {
        for _ in 0..2 {
            let active = black_box(&mut *index);
            let metadata = black_box(file);
            if TRACK {
                active.modified(metadata);
            }
        }
    }
    (cpu() - start).as_nanos()
}

fn writes(dir: &std::path::Path, docs: &[(String, String)]) {
    let mut index = search::Index::build(dir, true, None).unwrap();
    let query = "escalate to payments";
    let expected = serde_json::to_vec(
        &docs
            .iter()
            .filter(|(_, s)| s.contains(query))
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
    )
    .unwrap();
    let cases = [
        ("one_answer", 1, 1, 512),
        ("four_answers", 1, 1, 512),
        ("same10", 10, 1, 128),
        ("batch10", 10, 10, 64),
        ("batch100", 100, 100, 16),
    ];
    println!("case,round,iterations,saves,files,track_cpu_ns,control_cpu_ns");
    for round in 0..=24 {
        for step in 0..cases.len() {
            let (case, saves, distinct, iterations) = cases[(round + step) % cases.len()];
            let files: Vec<_> = (0..saves)
                .map(|n| dir.join(&docs[n % distinct].0).metadata().unwrap())
                .collect();
            let (mut track, mut control) = (0, 0);
            for i in 0..iterations {
                assert_eq!(index.query(query).unwrap(), expected);
                if case != "one_answer" {
                    for miss in ["absent-a", "absent-b", "absent-c"] {
                        assert_eq!(index.query(miss).unwrap(), b"[]");
                    }
                }
                assert!(!index.pending());
                if i % 2 == 0 {
                    control += notify::<false>(&mut index, &files);
                }
                track += notify::<true>(&mut index, &files);
                if i % 2 != 0 {
                    control += notify::<false>(&mut index, &files);
                }
                // Refresh unchanged files only to reset the next trial.
                assert!(index.pending());
                assert!(index.refresh(dir, true).unwrap());
            }
            println!("{case},{round},{iterations},{saves},{distinct},{track},{control}");
        }
    }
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
    if std::env::args().nth(1).as_deref() == Some("--writes") {
        return writes(dir, &docs);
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
