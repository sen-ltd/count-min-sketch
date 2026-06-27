//! cms — a Count-Min sketch on the command line.

mod cms;

use clap::{Parser as ClapParser, Subcommand};
use cms::CountMinSketch;
use std::io::Read;
use std::process::exit;

#[derive(ClapParser)]
#[command(
    name = "cms",
    version,
    about = "A Count-Min sketch on the command line — add, query frequencies, and inspect"
)]
struct Cli {
    /// Sketch state file (created on first `new`/`add`).
    #[arg(short, long, default_value = ".cms", global = true)]
    file: String,

    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Create a new empty sketch sized for an error factor and confidence
    /// (overwrites any existing state file).
    New {
        /// Error factor ε: estimates overshoot by at most ε·N.
        #[arg(short = 'e', long, default_value_t = 0.001)]
        epsilon: f64,
        /// Failure probability δ: the ε·N bound holds with probability ≥ 1-δ.
        #[arg(short = 'd', long, default_value_t = 0.01)]
        delta: f64,
    },
    /// Count occurrences, from positional args and/or a file (`--from`) or stdin.
    /// Each positional arg and each input line counts as one occurrence.
    Add {
        /// Items to count.
        items: Vec<String>,
        /// Read additional items, one per line, from this file ('-' = stdin).
        #[arg(long)]
        from: Option<String>,
    },
    /// Estimate the frequency of one or more items (min across rows).
    Query {
        /// Items to look up.
        items: Vec<String>,
    },
    /// Merge other sketch files into this one (counters summed element-wise).
    Merge {
        /// Sketch files to fold into `--file`.
        inputs: Vec<String>,
    },
    /// Show the sketch's dimensions, total count, memory, and error bound.
    Info,
}

fn die(msg: impl std::fmt::Display) -> ! {
    eprintln!("error: {}", msg);
    exit(2);
}

fn load(path: &str) -> CountMinSketch {
    let data = std::fs::read(path).unwrap_or_else(|_| {
        die(format!("no sketch at {:?} — run `cms new` or `cms add` first", path))
    });
    CountMinSketch::deserialize(&data).unwrap_or_else(|e| die(e))
}

fn load_or_default(path: &str) -> CountMinSketch {
    match std::fs::read(path) {
        Ok(data) => CountMinSketch::deserialize(&data).unwrap_or_else(|e| die(e)),
        Err(_) => CountMinSketch::with_error(0.001, 0.01),
    }
}

fn save(path: &str, cms: &CountMinSketch) {
    if let Err(e) = std::fs::write(path, cms.serialize()) {
        die(format!("cannot write {:?}: {}", path, e));
    }
}

fn read_lines(from: &str) -> Vec<String> {
    let text = if from == "-" {
        let mut s = String::new();
        if std::io::stdin().read_to_string(&mut s).is_err() {
            die("failed to read stdin");
        }
        s
    } else {
        std::fs::read_to_string(from).unwrap_or_else(|e| die(format!("cannot read {:?}: {}", from, e)))
    };
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect()
}

fn human_bytes(b: usize) -> String {
    if b >= 1 << 20 {
        format!("{:.1} MiB", b as f64 / (1u64 << 20) as f64)
    } else if b >= 1 << 10 {
        format!("{:.0} KiB", b as f64 / (1u64 << 10) as f64)
    } else {
        format!("{} B", b)
    }
}

fn main() {
    let cli = Cli::parse();

    match cli.cmd {
        Cmd::New { epsilon, delta } => {
            if !(0.0..1.0).contains(&epsilon) || epsilon <= 0.0 {
                die("--epsilon must be between 0 and 1 (exclusive)");
            }
            if !(0.0..1.0).contains(&delta) || delta <= 0.0 {
                die("--delta must be between 0 and 1 (exclusive)");
            }
            let cms = CountMinSketch::with_error(epsilon, delta);
            save(&cli.file, &cms);
            println!(
                "created {}  ε={}  δ={}  w={}  d={}  table={} counters ({})",
                cli.file, epsilon, delta, cms.w, cms.d, cms.w * cms.d, human_bytes(cms.memory_bytes())
            );
        }

        Cmd::Add { items, from } => {
            let mut cms = load_or_default(&cli.file);
            let mut all = items;
            if let Some(src) = from {
                all.extend(read_lines(&src));
            }
            if all.is_empty() {
                die("nothing to add — pass items or --from FILE");
            }
            for item in &all {
                cms.add(item, 1);
            }
            save(&cli.file, &cms);
            println!(
                "added {} occurrences  total N={}  w={}  d={}  error bound ε·N≈{:.0}",
                all.len(),
                cms.total,
                cms.w,
                cms.d,
                cms.error_bound()
            );
        }

        Cmd::Query { items } => {
            if items.is_empty() {
                die("nothing to query — pass one or more items");
            }
            let cms = load(&cli.file);
            let w = items.iter().map(|s| s.chars().count()).max().unwrap_or(0).min(40);
            for item in &items {
                println!("{:<width$}  {}", item, cms.estimate(item), width = w);
            }
        }

        Cmd::Merge { inputs } => {
            if inputs.is_empty() {
                die("nothing to merge — pass one or more sketch files");
            }
            let mut acc = load(&cli.file);
            for path in &inputs {
                let other = load(path);
                acc.merge(&other).unwrap_or_else(|e| die(format!("{}: {}", path, e)));
            }
            save(&cli.file, &acc);
            println!(
                "merged {} sketch(es) into {}  total N={}",
                inputs.len(),
                cli.file,
                acc.total
            );
        }

        Cmd::Info => {
            let cms = load(&cli.file);
            println!("file         {}", cli.file);
            println!("columns (w)  {}", cms.w);
            println!("rows (d)     {}", cms.d);
            println!("counters     {}  ({})", cms.w * cms.d, human_bytes(cms.memory_bytes()));
            println!("total (N)    {}", cms.total);
            println!("error bound  ε·N ≈ {:.0}  (ε≈{:.4})", cms.error_bound(), std::f64::consts::E / cms.w as f64);
        }
    }
}
