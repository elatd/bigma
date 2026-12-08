//! `bigma-cli` — the same engine as the Bigma app, for scripted or scheduled
//! backups and for testing.
//!
//!   bigma-cli archive --dest "~/Documents/Figma Archive" --link <team/folder/file URL>…
//!   bigma-cli scan    --link <URL>…
//!   bigma-cli verify  --dest <archive folder>
//!   bigma-cli import  --dest <archive folder> <file.fig>…
//!
//! The token is read from --token or the FIGMA_TOKEN environment variable.

use bigma_core::archive::{Engine, EngineOptions, RunOutcome};
use bigma_core::figma::{ClientEvent, FigmaClient, RateConfig, DEFAULT_API_BASE};
use bigma_core::progress::ProgressTracker;
use bigma_core::store::{Archive, SourceRecord};
use bigma_core::urls::{parse_links, FigmaRef};
use bigma_core::util::human_bytes;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

struct Args {
    cmd: String,
    token: Option<String>,
    links: Vec<String>,
    dest: Option<PathBuf>,
    api_base: String,
    deep: bool,
    unlimited: bool,
    only: Option<HashSet<String>>,
    stop_after: Option<u64>,
    json: bool,
    rest: Vec<String>,
}

fn usage() -> ! {
    eprintln!(
        "bigma-cli {} — archive a Figma account to a folder\n\n\
         USAGE:\n  bigma-cli archive --dest <folder> [--link <url>]… [--deep]\n  bigma-cli scan [--link <url>]…\n  bigma-cli verify --dest <folder>\n  bigma-cli import --dest <folder> <file.fig>…\n\n\
         Links can be team, folder or file URLs. When --link is omitted, the links saved in the archive are used.\n\
         Token: --token <token> or FIGMA_TOKEN environment variable.",
        bigma_core::version()
    );
    std::process::exit(2)
}

fn parse_args() -> Args {
    let mut it = std::env::args().skip(1);
    let cmd = it.next().unwrap_or_else(|| usage());
    let mut a = Args {
        cmd,
        token: std::env::var("FIGMA_TOKEN").ok(),
        links: vec![],
        dest: None,
        api_base: DEFAULT_API_BASE.into(),
        deep: false,
        unlimited: false,
        only: None,
        stop_after: None,
        json: false,
        rest: vec![],
    };
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--token" => a.token = it.next(),
            "--link" => a.links.push(it.next().unwrap_or_else(|| usage())),
            "--dest" => a.dest = it.next().map(|d| expand_home(&d)),
            "--api-base" => a.api_base = it.next().unwrap_or_else(|| usage()),
            "--deep" => a.deep = true,
            "--unlimited" => a.unlimited = true,
            "--json" => a.json = true,
            "--only" => a.only = it.next().map(|s| s.split(',').map(str::to_string).collect()),
            "--stop-after" => a.stop_after = it.next().and_then(|s| s.parse().ok()),
            "-h" | "--help" => usage(),
            other => a.rest.push(other.to_string()),
        }
    }
    a
}

fn expand_home(p: &str) -> PathBuf {
    if let Some(rest) = p.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(p)
}

#[tokio::main]
async fn main() {
    let args = parse_args();
    match args.cmd.as_str() {
        "verify" => cmd_verify(&args),
        "import" => cmd_import(&args),
        "scan" | "archive" => cmd_archive(args).await,
        _ => usage(),
    }
}

fn cmd_verify(args: &Args) {
    let dest = args.dest.clone().unwrap_or_else(|| usage());
    let archive = Archive::new(&dest);
    let v = bigma_core::verify::verify_archive(&archive, None, &CancellationToken::new());
    println!("{}", serde_json::to_string_pretty(&v).unwrap());
    std::process::exit(if v.status == "verified" { 0 } else { 1 });
}

fn cmd_import(args: &Args) {
    let dest = args.dest.clone().unwrap_or_else(|| usage());
    let paths: Vec<PathBuf> = args.rest.iter().map(PathBuf::from).collect();
    let results = bigma_core::native::import(&Archive::new(&dest), &paths);
    println!("{}", serde_json::to_string_pretty(&results).unwrap());
}

async fn cmd_archive(args: Args) {
    let token = args.token.clone().unwrap_or_else(|| {
        eprintln!("No token. Pass --token or set FIGMA_TOKEN.");
        std::process::exit(2)
    });

    // Sources: --link arguments, else those remembered by the archive.
    let mut refs: Vec<FigmaRef> = Vec::new();
    for l in &args.links {
        let parsed = parse_links(l);
        for u in &parsed.unrecognized {
            eprintln!("Skipping {}: {}", u.input, u.reason);
        }
        refs.extend(parsed.refs);
    }
    let archive = args.dest.as_ref().map(Archive::new);
    if refs.is_empty() {
        if let Some(a) = &archive {
            if let Ok(st) = a.load_state() {
                refs = st.sources.iter().map(|s| s.link.clone()).collect();
            }
        }
    }
    if refs.is_empty() {
        eprintln!("Nothing to archive: pass --link with a team, folder or file URL.");
        std::process::exit(2)
    }

    let rates = if args.unlimited { RateConfig::unlimited() } else { RateConfig::default() };
    let progress = ProgressTracker::new(Some(Arc::new(|_p: &bigma_core::progress::Progress| {})));
    let mut client = FigmaClient::with_options(token, &args.api_base, rates);
    {
        let progress = progress.clone();
        client.set_event_sink(Arc::new(move |e| {
            if let ClientEvent::RateLimited { wait_ms, .. } = e {
                progress.update(|p| p.message = Some(format!("Figma asked us to wait {}s", wait_ms / 1000)));
            }
        }));
    }
    let client = Arc::new(client);
    let cancel = CancellationToken::new();

    eprintln!("Scanning…");
    let scan = match bigma_core::scan::scan(&client, &refs, &|_p| {}, &cancel).await {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Scan failed: {e}");
            std::process::exit(1)
        }
    };
    let summary = bigma_core::scan::summarize(&scan);
    eprintln!("Found {} files in {} folders across {} teams.", summary.files, summary.folders, summary.teams);
    for p in &scan.problems {
        eprintln!("  ! {} — {}: {}", p.source, p.title, p.detail);
    }
    if args.cmd == "scan" {
        println!("{}", serde_json::to_string_pretty(&scan).unwrap());
        return;
    }

    let dest = args.dest.clone().unwrap_or_else(|| usage());
    let archive = Archive::new(&dest);
    if let Ok(mut st) = archive.load_state() {
        let mut seen: HashSet<String> = st.sources.iter().map(|s| s.link.identity()).collect();
        for r in &refs {
            if seen.insert(r.identity()) {
                st.sources.push(SourceRecord { link: r.clone(), name: None, added_at: Some(bigma_core::util::now_iso()) });
            }
        }
        let _ = std::fs::create_dir_all(&dest);
        let _ = archive.save_state(&st);
    }

    let opts = EngineOptions { deep: args.deep, only: args.only.clone(), ..Default::default() };
    let engine = Engine::new(&dest, client.clone(), progress.clone(), cancel.clone(), opts);

    if let Some(secs) = args.stop_after {
        let c = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(secs)).await;
            eprintln!("(stopping after {secs}s, as asked)");
            c.cancel();
        });
    }
    let reporter = {
        let progress = progress.clone();
        let quiet = args.json;
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(1000)).await;
                if quiet {
                    continue;
                }
                let p = progress.snapshot();
                let cur = p.current.first().map(|c| format!("{} — {}", c.path_label, c.step)).unwrap_or_default();
                eprintln!(
                    "[{:>5.1}%] {}/{} files · {} screens · {} · {}{}",
                    p.percent,
                    p.files_done,
                    p.files_total,
                    p.screens_done,
                    human_bytes(p.bytes_written),
                    cur,
                    p.message.map(|m| format!(" · {m}")).unwrap_or_default()
                );
            }
        })
    };
    let outcome = engine.run(&scan).await;
    reporter.abort();
    let api = client.stats.snapshot();
    println!("{}", serde_json::to_string_pretty(&serde_json::json!({"outcome": outcome, "api": api})).unwrap());
    let code = match outcome {
        RunOutcome::Finished { .. } => 0,
        RunOutcome::Paused => 3,
        _ => 1,
    };
    std::process::exit(code);
}
