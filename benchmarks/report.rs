//! Summarize only complete, balanced tables. Usage: report CSV ROUNDS
use std::{collections::BTreeMap, env, fs};
fn stats(mut x: Vec<f64>) -> (f64, f64) {
    x.sort_by(f64::total_cmp);
    let n = x.len();
    (
        (x[(n - 1) / 2] + x[n / 2]) / 2.,
        x[(95 * n).div_ceil(100) - 1],
    )
}
fn main() {
    let args: Vec<_> = env::args().collect();
    let rounds: usize = args[2].parse().unwrap();
    let input = fs::read_to_string(&args[1]).unwrap();
    let mut rows = BTreeMap::new();
    let mut metrics = Vec::new();
    let mut labels = Vec::new();
    for line in input.lines().skip(1) {
        let fields: Vec<_> = line.split(',').collect();
        let [files, commits, r, engine, m, value, unit, count] = fields[..] else {
            panic!("bad row {line}")
        };
        let r: usize = r.parse().unwrap();
        let value: f64 = value.parse().unwrap();
        assert!(r <= rounds && value.is_finite() && value >= 0.);
        if !metrics.contains(&m) {
            metrics.push(m);
        }
        if !labels.contains(&engine) {
            labels.push(engine);
        }
        assert!(rows
            .insert((files, commits, r, engine, m), (value, unit, count))
            .is_none());
    }
    assert!(
        labels == ["python", "rust"]
            || labels == ["file", "tcp"]
            || labels == ["default", "cached"]
    );
    let fixtures: &[(&str, &str)] = if rows.keys().any(|k| k.0 == "5359") {
        &[("5359", "55162")]
    } else {
        &[("128", "12"), ("1536", "96"), ("12288", "384")]
    };
    for &(files, commits) in fixtures {
        let unit = if files == "5359" {
            "WordPress files"
        } else {
            "documents"
        };
        println!("\n### {files} {unit} and {commits} commits\n");
        let (a, b) = (labels[0], labels[1]);
        println!("| Metric | {a} median | {a} p95 | {b} median | {b} p95 | {a} / {b} | {a} per s | {b} per s |\n|---|---:|---:|---:|---:|---:|---:|---:|");
        for &m in &metrics {
            let (_, u, c) = rows[&(files, commits, 0, a, m)];
            let get = |e| {
                stats(
                    (1..=rounds)
                        .map(|i| {
                            let (v, unit, count) = rows[&(files, commits, i, e, m)];
                            assert_eq!((unit, count), (u, c));
                            v
                        })
                        .collect(),
                )
            };
            assert!(rows.contains_key(&(files, commits, 0, b, m)));
            let (ma, pa) = get(a);
            let (mb, pb) = get(b);
            let rate = |v: f64| {
                if c == "0" {
                    "—".to_string()
                } else {
                    format!("{:.2}", c.parse::<f64>().unwrap() * 1000. / v)
                }
            };
            let prec = if u == "percent" { 3 } else { 2 };
            println!("| {m} ({u}) | {ma:.prec$} | {pa:.prec$} | {mb:.prec$} | {pb:.prec$} | {:.2}× | {} | {} |",ma/mb,rate(ma),rate(mb));
        }
    }
    assert_eq!(
        rows.len(),
        fixtures.len() * 2 * (rounds + 1) * metrics.len()
    );
}
