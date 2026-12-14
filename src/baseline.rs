use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::hashes::Hashes;
use crate::layout::{Finding, PageLayout, Rule};

pub const VERSION: u32 = 3;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct BaselineEntry {
    pub page: String,
    /// Empty in entries of version 2 and older, which are known by `path`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub anchor: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
    pub rule: Rule,
    pub subject: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
}

impl BaselineEntry {
    fn describe(&self) -> String {
        let condition = self
            .condition
            .as_deref()
            .map(|c| format!(" [{c}]"))
            .unwrap_or_default();
        let element = if self.anchor.is_empty() {
            &self.path
        } else {
            &self.anchor
        };
        format!(
            "{} {element} {} {:?}{condition}",
            self.page,
            self.rule.name(),
            self.subject
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recorded {
    #[serde(flatten)]
    pub entry: BaselineEntry,
    /// How bad the finding was: pixels, a contrast deficit or a count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measure: Option<f32>,
}

/// What a run checked. A run comparing against a baseline must check at
/// least as much, or findings could vanish by checking less.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunRecord {
    pub command: String,
    pub rules: Vec<String>,
    /// Empty: every rule fails the run.
    pub fail_on: Vec<String>,
    pub themes: Vec<String>,
    pub states: Vec<String>,
    pub stress: Vec<String>,
    pub device: String,
    pub viewports: Vec<String>,
    pub constraints: Vec<String>,
}

impl RunRecord {
    pub fn dropped_from(&self, was: &RunRecord) -> Vec<String> {
        let mut out = Vec::new();
        let mut missing = |what: &str, was: &[String], now: &[String]| {
            let gone: Vec<&String> = was.iter().filter(|w| !now.contains(w)).collect();
            if gone.is_empty() {
                return;
            }
            let mut shown: Vec<&str> = gone.iter().take(6).map(|s| s.as_str()).collect();
            let more = gone.len().saturating_sub(6);
            let tail = if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            };
            shown.dedup();
            out.push(format!("{what} {}{tail}", shown.join(", ")));
        };
        missing("rule", &was.rules, &self.rules);
        let effective = |r: &RunRecord| {
            if r.fail_on.is_empty() {
                r.rules.clone()
            } else {
                r.fail_on.clone()
            }
        };
        missing("--fail-on", &effective(was), &effective(self));
        missing("--theme", &was.themes, &self.themes);
        missing("--state", &was.states, &self.states);
        missing("--stress", &was.stress, &self.stress);
        missing("viewport", &was.viewports, &self.viewports);
        missing("constraint", &was.constraints, &self.constraints);
        if was.device != self.device {
            out.push(format!("--device {}", was.device));
        }
        out
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Baseline {
    /// 0 for files written before measures and run options were recorded.
    #[serde(default)]
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<RunRecord>,
    /// `--hash-class` patterns beyond the defaults.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hash_classes: Vec<String>,
    pub findings: Vec<Recorded>,
    #[serde(skip)]
    hashes: Hashes,
}

#[derive(Debug, Clone, Serialize)]
pub struct Change {
    #[serde(flatten)]
    pub entry: BaselineEntry,
    pub was: f32,
    pub now: f32,
}

#[derive(Debug, Default, Serialize)]
pub struct Comparison {
    pub new: Vec<BaselineEntry>,
    pub worse: Vec<Change>,
    pub improved: Vec<Change>,
    pub fixed: Vec<BaselineEntry>,
}

/// Changes smaller than this are font rounding, not a worse finding.
fn tolerance(rule: Rule) -> f32 {
    if rule == Rule::Contrast { 0.05 } else { 0.5 }
}

fn anchored(page: &str, f: &Finding, hashes: &Hashes) -> BaselineEntry {
    BaselineEntry {
        page: page.to_string(),
        anchor: hashes.normalise(&f.anchor),
        path: String::new(),
        rule: f.rule,
        subject: hashes.normalise(&f.fingerprint),
        condition: f.condition.clone(),
    }
}

type Known<'a> = BTreeMap<&'a BaselineEntry, Option<f32>>;

fn worst(a: Option<f32>, b: Option<f32>) -> Option<f32> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

impl Baseline {
    /// Reads `path`, its entries normalised with `hashes` and the patterns
    /// the file records.
    pub fn read(path: &Path, hashes: &Hashes) -> Result<Baseline> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading baseline {}", path.display()))?;
        let mut baseline: Baseline = serde_json::from_str(&text)
            .with_context(|| format!("parsing baseline {}", path.display()))?;
        if baseline.version > VERSION {
            bail!(
                "baseline {} has version {}: this cssdiff reads up to {VERSION}",
                path.display(),
                baseline.version
            );
        }
        baseline.hashes = hashes.clone();
        baseline
            .hashes
            .extend(&baseline.hash_classes)
            .with_context(|| format!("baseline {}", path.display()))?;
        let mut merged: BTreeMap<BaselineEntry, Option<f32>> = BTreeMap::new();
        for r in std::mem::take(&mut baseline.findings) {
            let mut entry = r.entry;
            entry.anchor = baseline.hashes.normalise(&entry.anchor);
            entry.subject = baseline.hashes.normalise(&entry.subject);
            let measure = merged.entry(entry).or_insert(r.measure);
            *measure = worst(*measure, r.measure);
        }
        baseline.findings = merged
            .into_iter()
            .map(|(entry, measure)| Recorded { entry, measure })
            .collect();
        Ok(baseline)
    }

    /// The patterns given to [`Baseline::read`] and the ones the file records.
    pub fn hashes(&self) -> &Hashes {
        &self.hashes
    }

    /// Version 2 or later: entries record their measure.
    pub fn measured(&self) -> bool {
        self.version >= 2
    }

    /// Entries known by structural path, from before anchors.
    pub fn unanchored(&self) -> usize {
        self.findings
            .iter()
            .filter(|r| r.entry.anchor.is_empty())
            .count()
    }

    fn known(&self) -> Known<'_> {
        let measured = self.measured();
        self.findings
            .iter()
            .map(|r| (&r.entry, if measured { r.measure } else { None }))
            .collect()
    }

    /// The entry `f` matches: by anchor, else by path for older entries, else
    /// its anchored key, which no entry has.
    fn resolve(&self, known: &Known, page: &str, f: &Finding) -> BaselineEntry {
        let key = anchored(page, f, &self.hashes);
        if known.contains_key(&key) {
            return key;
        }
        let by_path = BaselineEntry {
            anchor: String::new(),
            path: f.path.clone(),
            subject: self.hashes.normalise(if self.measured() {
                &f.labelled
            } else {
                &f.subject
            }),
            ..key.clone()
        };
        if known.contains_key(&by_path) {
            by_path
        } else {
            key
        }
    }

    pub fn of(pages: &[PageLayout], run: RunRecord, hashes: &Hashes) -> Baseline {
        let mut found: BTreeMap<BaselineEntry, Option<f32>> = BTreeMap::new();
        for page in pages {
            for f in &page.findings {
                let measure = found.entry(anchored(&page.page, f, hashes)).or_default();
                *measure = worst(*measure, f.excess);
            }
        }
        Baseline {
            version: VERSION,
            run: Some(run),
            hash_classes: hashes.extra(),
            findings: found
                .into_iter()
                .map(|(entry, measure)| Recorded {
                    entry,
                    measure: measure
                        .map(|m| (m * 100.0).round() / 100.0)
                        .filter(|m| m.is_finite()),
                })
                .collect(),
            hashes: hashes.clone(),
        }
    }

    pub fn write(&self, path: &Path) -> Result<()> {
        std::fs::write(path, serde_json::to_string_pretty(self)? + "\n")
            .with_context(|| format!("writing baseline {}", path.display()))
    }

    pub fn dropped(&self, run: &RunRecord) -> Vec<String> {
        self.run
            .as_ref()
            .map(|was| run.dropped_from(was))
            .unwrap_or_default()
    }

    /// The comparison, and `(page, finding)` indices the baseline covers.
    fn compare(&self, pages: &[PageLayout]) -> (Comparison, HashSet<(usize, usize)>) {
        let known = self.known();
        let keys: Vec<Vec<BaselineEntry>> = pages
            .iter()
            .map(|page| {
                page.findings
                    .iter()
                    .map(|f| self.resolve(&known, &page.page, f))
                    .collect()
            })
            .collect();
        let mut now: BTreeMap<BaselineEntry, Option<f32>> = BTreeMap::new();
        for (page, keys) in pages.iter().zip(&keys) {
            for (f, k) in page.findings.iter().zip(keys) {
                let measure = now.entry(k.clone()).or_default();
                *measure = worst(*measure, f.excess);
            }
        }
        let mut out = Comparison::default();
        let mut covered = HashSet::new();
        for (pi, page) in pages.iter().enumerate() {
            for (fi, f) in page.findings.iter().enumerate() {
                let Some(&was) = known.get(&keys[pi][fi]) else {
                    continue;
                };
                let worse = was
                    .zip(f.excess)
                    .is_some_and(|(was, now)| now > was + tolerance(f.rule));
                if !worse {
                    covered.insert((pi, fi));
                }
            }
        }
        for (k, measure) in &now {
            match known.get(k) {
                None => out.new.push(k.clone()),
                Some(&was) => {
                    if let (Some(was), Some(now)) = (was, *measure) {
                        let change = Change {
                            entry: k.clone(),
                            was,
                            now: (now * 100.0).round() / 100.0,
                        };
                        if now > was + tolerance(k.rule) {
                            out.worse.push(change);
                        } else if now < was - tolerance(k.rule) {
                            out.improved.push(change);
                        }
                    }
                }
            }
        }
        let checked: BTreeSet<&str> = pages.iter().map(|p| p.page.as_str()).collect();
        out.fixed = self
            .findings
            .iter()
            .map(|r| &r.entry)
            .filter(|e| checked.contains(e.page.as_str()) && !now.contains_key(*e))
            .cloned()
            .collect();
        (out, covered)
    }

    /// Drops the findings the baseline covers, keeping new and worse ones.
    pub fn apply(&self, pages: &mut [PageLayout]) -> Comparison {
        let (comparison, covered) = self.compare(pages);
        for (pi, page) in pages.iter_mut().enumerate() {
            let mut fi = 0;
            page.findings.retain(|_| {
                fi += 1;
                !covered.contains(&(pi, fi - 1))
            });
        }
        comparison
    }

    /// Writes the findings of `pages` to `path`. Onto an existing baseline,
    /// only fixed findings and better measures may change it: a new or worse
    /// finding, or a run checking less than the one that wrote it, is refused.
    pub fn update(
        path: &Path,
        pages: &[PageLayout],
        run: RunRecord,
        hashes: &Hashes,
    ) -> Result<()> {
        if !path.exists() {
            return Baseline::of(pages, run, hashes).write(path);
        }
        let old = Baseline::read(path, hashes)?;
        let mut fresh = Baseline::of(pages, run.clone(), old.hashes());
        let dropped = old.dropped(&run);
        if !dropped.is_empty() {
            bail!(
                "refusing to rewrite baseline {}: this run checks less than the one that wrote it (drops {})",
                path.display(),
                dropped.join("; ")
            );
        }
        let (comparison, _) = old.compare(pages);
        if !comparison.new.is_empty() || !comparison.worse.is_empty() {
            let mut message = format!(
                "refusing to grow baseline {}: {} new and {} worse finding(s); fix them instead",
                path.display(),
                comparison.new.len(),
                comparison.worse.len()
            );
            for e in &comparison.new {
                write!(message, "\n  new: {}", e.describe()).unwrap();
            }
            for c in &comparison.worse {
                write!(
                    message,
                    "\n  worse: {} (was {}, now {})",
                    c.entry.describe(),
                    c.was,
                    c.now
                )
                .unwrap();
            }
            bail!(message);
        }
        if old.measured() {
            let known = old.known();
            let mut before: BTreeMap<BaselineEntry, Option<f32>> = BTreeMap::new();
            for page in pages {
                for f in &page.findings {
                    if let Some(&was) = known.get(&old.resolve(&known, &page.page, f)) {
                        before.insert(anchored(&page.page, f, old.hashes()), was);
                    }
                }
            }
            for r in &mut fresh.findings {
                if let Some(&was) = before.get(&r.entry) {
                    r.measure = match (was, r.measure) {
                        (Some(a), Some(b)) => Some(a.min(b)),
                        (a, b) => a.or(b),
                    };
                }
            }
        }
        let checked: BTreeSet<&str> = pages.iter().map(|p| p.page.as_str()).collect();
        fresh.findings.extend(
            old.findings
                .into_iter()
                .filter(|r| !checked.contains(r.entry.page.as_str())),
        );
        fresh.findings.sort_by(|a, b| a.entry.cmp(&b.entry));
        fresh.write(path)
    }
}

impl Comparison {
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for c in &self.worse {
            writeln!(
                out,
                "worse: {} (was {}, now {})",
                c.entry.describe(),
                c.was,
                c.now
            )
            .unwrap();
        }
        for c in &self.improved {
            writeln!(
                out,
                "improved: {} (was {}, now {})",
                c.entry.describe(),
                c.was,
                c.now
            )
            .unwrap();
        }
        out
    }
}
