//! File-only agent. Run inside a root containing the static binary and /memory.
use std::{
    env, fs,
    io::{self, Write},
    thread,
    time::Duration,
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
