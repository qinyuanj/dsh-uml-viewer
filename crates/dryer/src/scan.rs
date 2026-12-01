use crate::discover;
use crate::extract::{Entry, entries_in_source};
use crate::names;
use quality_core::grammar::read_source;
use quality_core::language::Language;
use quality_core::paths::{posix, relative_posix};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub(crate) struct Span {
    pub file: String,
    pub start: usize,
    pub end: usize,
    pub namespace: Option<String>,
    pub name: Option<String>,
}
pub(crate) struct Candidate {
    pub score: f64,
    pub language: Language,
    pub left: Span,
    pub right: Span,
    pub left_nodes: usize,
    pub right_nodes: usize,
}

pub(crate) fn keep(entry: &Entry, min_lines: usize, min_nodes: usize) -> bool {
    // Written as `end + 1 - start >= min_lines` because a huge count
    // (`int()` accepts arbitrary precision) must not overflow.
    entry.end_line + 1 - entry.start_line >= min_lines && entry.nodes >= min_nodes
}

fn scan_one(
    path: &Path,
    root: &Path,
    min_lines: usize,
    min_nodes: usize,
) -> io::Result<(Vec<Entry>, Option<String>)> {
    let Some(language) = discover::language_of(path) else {
        return Ok((Vec::new(), None));
    };
    let source = read_source(path)?;
    let file = relative_posix(path, root).expect("source inside project root");
    let (found, warning) = entries_in_source(language, &source, &posix(path), &file);
    let warning = warning.map(|warning| format!("{file}:{warning}"));
    let kept: Vec<Entry> = found
        .into_iter()
        .filter(|entry| keep(entry, min_lines, min_nodes))
        .collect();
    let named = if kept.is_empty() && language != Language::Lua {
        Vec::new()
    } else {
        names::named(kept, language, &source, &file, root)?
    };
    Ok((named, warning))
}

pub(crate) fn scan_files(
    files: &[PathBuf],
    root: &Path,
    min_lines: usize,
    min_nodes: usize,
) -> io::Result<(Vec<Entry>, Vec<String>)> {
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(files.len());
    if workers <= 1 {
        let mut entries = Vec::new();
        let mut warnings = Vec::new();
        for path in files {
            let (named, warning) = scan_one(path, root, min_lines, min_nodes)?;
            if let Some(warning) = warning {
                warnings.push(warning);
            }
            entries.extend(named);
        }
        return Ok((entries, warnings));
    }

    type ScanOutcome = io::Result<(Vec<Entry>, Option<String>)>;

    let next = std::sync::atomic::AtomicUsize::new(0);
    let slots: Vec<std::sync::Mutex<Option<ScanOutcome>>> = (0..files.len())
        .map(|_| std::sync::Mutex::new(None))
        .collect();

    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if index >= files.len() {
                        break;
                    }
                    let outcome = scan_one(&files[index], root, min_lines, min_nodes);
                    *slots[index].lock().expect("scan slot mutex") = Some(outcome);
                }
            });
        }
    });

    let mut entries = Vec::new();
    let mut warnings = Vec::new();
    for slot in slots {
        let outcome = slot
            .into_inner()
            .expect("scan slot mutex")
            .expect("every file scanned")?;
        if let Some(warning) = outcome.1 {
            warnings.push(warning);
        }
        entries.extend(outcome.0);
    }
    Ok((entries, warnings))
}

fn span(entry: &Entry) -> Span {
    Span {
        file: entry.file.clone(),
        start: entry.start_line,
        end: entry.end_line,
        namespace: entry.namespace.clone(),
        name: entry.name.clone(),
    }
}

fn sorted_intersection_len(a: &[u32], b: &[u32]) -> usize {
    let (mut i, mut j, mut count) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                count += 1;
                i += 1;
                j += 1;
            }
        }
    }
    count
}

fn same_span(left: &Entry, right: &Entry) -> bool {
    left.file == right.file
        && left.start_line == right.start_line
        && left.end_line == right.end_line
}

fn score_pair(left: &[u32], right: &[u32]) -> f64 {
    let intersection = sorted_intersection_len(left, right);
    let union = left.len() + right.len() - intersection;
    if union == 0 {
        0.0
    } else {
        intersection as f64 / union as f64
    }
}

pub(crate) fn duplicates(entries: Vec<Entry>, threshold: f64) -> Vec<Candidate> {
    if threshold > 1.0 {
        return Vec::new();
    }
    let mut by_language: std::collections::HashMap<Language, Vec<usize>> =
        std::collections::HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        by_language.entry(entry.language).or_default().push(index);
    }

    let mut pairs: Vec<(usize, usize, f64)> = Vec::new();
    let use_prefix = threshold > 0.0 && threshold <= 1.0;

    for indices in by_language.values() {
        if indices.len() < 2 {
            continue;
        }
        let mut intern: std::collections::HashMap<&str, u32> = std::collections::HashMap::new();
        let mut freq: Vec<u32> = Vec::new();
        let mut raw_sets: Vec<Vec<u32>> = Vec::with_capacity(indices.len());
        for &entry_idx in indices {
            let mut set = Vec::with_capacity(entries[entry_idx].fingerprints.len());
            for fp in &entries[entry_idx].fingerprints {
                let id = if let Some(&id) = intern.get(fp.as_str()) {
                    freq[id as usize] += 1;
                    id
                } else {
                    let id = freq.len() as u32;
                    intern.insert(fp.as_str(), id);
                    freq.push(1);
                    id
                };
                set.push(id);
            }
            raw_sets.push(set);
        }

        if !use_prefix {
            for set in &mut raw_sets {
                set.sort_unstable();
            }
            for a in 0..indices.len() {
                let left_idx = indices[a];
                for b in (a + 1)..indices.len() {
                    let right_idx = indices[b];
                    if same_span(&entries[left_idx], &entries[right_idx]) {
                        continue;
                    }
                    let score = score_pair(&raw_sets[a], &raw_sets[b]);
                    // Python skips only `score < threshold`; NaN therefore keeps pairs.
                    if score.partial_cmp(&threshold) != Some(std::cmp::Ordering::Less) {
                        pairs.push((left_idx, right_idx, score));
                    }
                }
            }
            continue;
        }

        // Remap fingerprint IDs in ascending document-frequency order so the
        // prefix filter indexes the rarest subtrees first.
        let mut order: Vec<u32> = (0..freq.len() as u32).collect();
        order.sort_unstable_by_key(|&id| freq[id as usize]);
        let mut rank = vec![0u32; freq.len()];
        for (new_id, &old_id) in order.iter().enumerate() {
            rank[old_id as usize] = new_id as u32;
        }
        for set in &mut raw_sets {
            for id in set.iter_mut() {
                *id = rank[*id as usize];
            }
            set.sort_unstable();
        }

        let mut postings: Vec<Vec<usize>> = vec![Vec::new(); freq.len()];
        let mut seen_mark: Vec<u32> = vec![0; indices.len()];
        let mut candidates: Vec<usize> = Vec::new();
        let mut stamp: u32 = 0;

        for (local_i, set_i) in raw_sets.iter().enumerate() {
            let len_i = set_i.len();
            if len_i == 0 {
                continue;
            }
            let min_overlap = ((threshold * len_i as f64).floor() as usize).saturating_sub(1);
            let prefix_len = (len_i - min_overlap + 1).min(len_i);

            stamp = stamp.wrapping_add(1);
            if stamp == 0 {
                seen_mark.fill(0);
                stamp = 1;
            }
            candidates.clear();
            for &token in &set_i[..prefix_len] {
                for &local_j in &postings[token as usize] {
                    if seen_mark[local_j] != stamp {
                        seen_mark[local_j] = stamp;
                        candidates.push(local_j);
                    }
                }
            }

            let right_idx = indices[local_i];
            for &local_j in &candidates {
                let left_idx = indices[local_j];
                if same_span(&entries[left_idx], &entries[right_idx]) {
                    continue;
                }
                let set_j = &raw_sets[local_j];
                let min_len = len_i.min(set_j.len());
                let max_len = len_i.max(set_j.len());
                if (min_len as f64 / max_len as f64) < threshold {
                    continue;
                }
                let score = score_pair(set_j, set_i);
                if score.partial_cmp(&threshold) != Some(std::cmp::Ordering::Less) {
                    pairs.push((left_idx, right_idx, score));
                }
            }

            for &token in &set_i[..prefix_len] {
                postings[token as usize].push(local_i);
            }
        }
    }

    // Restore original nested-loop (left, right) encounter order before the
    // stable sort so tie-breaking matches Python identically.
    pairs.sort_unstable_by_key(|&(left, right, _)| (left, right));

    let mut found: Vec<Candidate> = pairs
        .into_iter()
        .map(|(left_idx, right_idx, score)| {
            let left = &entries[left_idx];
            let right = &entries[right_idx];
            Candidate {
                score,
                language: left.language,
                left: span(left),
                right: span(right),
                left_nodes: left.nodes,
                right_nodes: right.nodes,
            }
        })
        .collect();

    // Python groups by language before pairing; within one language the order
    // is the same, so the stable sort breaks ties identically.
    found.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.language.name().cmp(b.language.name()))
            .then_with(|| a.left.file.cmp(&b.left.file))
            .then_with(|| a.left.start.cmp(&b.left.start))
            .then_with(|| a.right.file.cmp(&b.right.file))
            .then_with(|| a.right.start.cmp(&b.right.start))
    });
    found
}
