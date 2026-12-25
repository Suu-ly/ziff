//! Run with cargo test --lib syntax::benchmark -- --ignored --nocapture
use super::*;
use crate::search::Block;
use std::time::Instant;

#[test]
#[ignore = "manual timing comparison"]
fn visible_lines() {
    let row = "export const Card = (p: Props) => <button title={p.label}>{p.value}</button>;\n";
    for (file, text, count) in [
        ("small.tsx", row.repeat(8), 100),
        ("large.tsx", row.repeat(6000), 1),
        (
            "nested.md",
            format!("\n```tsx\n{}```\n", row.repeat(30)).repeat(30),
            1,
        ),
        (
            "minified.tsx",
            format!("{}\n{}", " ".repeat(40000), row.repeat(100)),
            1,
        ),
        ("huge.tsx", row.repeat(28000), 1),
    ] {
        if std::env::var_os("ZIFF_BENCH_BASELINE").is_some()
            && matches!(file, "minified.tsx" | "huge.tsx")
        {
            continue;
        }
        let block = Block::source(&text);
        let cache = SharedCache::default();
        let mut trees = pages::Trees::default();
        let mut pages = pages::Pages::default();
        let cancelled = std::sync::atomic::AtomicBool::new(false);
        let mut ids = (0..count).map(|i| i.to_string()).collect::<Vec<_>>();
        for mode in ["cold", "warm"] {
            let start = Instant::now();
            let mut hits = 0;
            for id in &ids {
                if let Some(table) = highlight_block(Path::new(file), &block, Some(id), &cache) {
                    let start = block.rows.len() / 2;
                    let visible = start..(start + 64).min(block.rows.len());
                    if let Some(source) = &table.paged {
                        for row in visible {
                            let key = pages::Key::new(source, row);
                            if !pages.contains(&key)
                                && !source.exhausted()
                                && let Some(page) = trees.render(pages::PageJob {
                                    key,
                                    block: &block,
                                    cancelled: &cancelled,
                                })
                            {
                                pages.insert(page);
                            }
                            hits += pages.line(source, row).len();
                        }
                    } else {
                        hits += table
                            .tokens
                            .iter()
                            .skip(start)
                            .take(64)
                            .map(Vec::len)
                            .sum::<usize>();
                    }
                }
            }
            eprintln!(
                "{file} x{count} {mode} {:?}, visible spans {hits}",
                start.elapsed()
            );
            ids.reverse();
        }
    }
}

#[test]
#[ignore = "manual scrolling latency comparison"]
fn scroll_pages() {
    let row = "export const Card = (p: Props) => <button title={p.label}>{p.value}</button>;\n";
    let block = Block::source(&row.repeat(6000));
    let cache = SharedCache::default();
    let table = highlight_block(Path::new("scroll.tsx"), &block, Some("id"), &cache).unwrap();
    let source = table.paged.as_ref().unwrap();
    let mut trees = pages::Trees::default();
    let mut pages = pages::Pages::default();
    let cancelled = std::sync::atomic::AtomicBool::new(false);
    for mode in ["forward", "cached"] {
        let mut times = Vec::new();
        for row in (0..5900).step_by(96) {
            let start = Instant::now();
            let key = pages::Key::new(source, row);
            if !pages.contains(&key) {
                pages.insert(
                    trees
                        .render(pages::PageJob {
                            key,
                            block: &block,
                            cancelled: &cancelled,
                        })
                        .unwrap(),
                );
            }
            for i in row..row + 64 {
                assert!(!pages.line(source, i).is_empty());
            }
            times.push(start.elapsed());
        }
        let first = times.remove(0);
        times.sort();
        eprintln!(
            "{mode}: first {first:?}, remaining median {:?}, p95 {:?}",
            times[times.len() / 2],
            times[times.len() * 95 / 100]
        );
    }
}
