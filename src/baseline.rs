use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::layout::{Finding, PageLayout, Rule};

pub const VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct BaselineEntry {
    pub page: String,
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
        format!(
            "{} {} {} {:?}{condition}",
            self.page,
            self.path,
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
    pub findings: Vec<Recorded>,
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

fn key(page: &str, f: &Finding, legacy: bool) -> BaselineEntry {
    BaselineEntry {
        page: page.to_string(),
        path: f.path.clone(),
        rule: f.rule,
        subject: if legacy {
            f.subject.clone()
        } else {
            f.fingerprint.clone()
        },
        condition: f.condition.clone(),
    }
}

fn worst(a: Option<f32>, b: Option<f32>) -> Option<f32> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

impl Baseline {
    pub fn read(path: &Path) -> Result<Baseline> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading baseline {}", path.display()))?;
        let baseline: Baseline = serde_json::from_str(&text)
            .with_context(|| format!("parsing baseline {}", path.display()))?;
        if baseline.version > VERSION {
            bail!(
                "baseline {} has version {}: this cssdiff reads up to {VERSION}",
                path.display(),
                baseline.version
            );
        }
        Ok(baseline)
    }

    pub fn legacy(&self) -> bool {
        self.version < VERSION
    }

    pub fn of(pages: &[PageLayout], run: RunRecord) -> Baseline {
        let mut found: BTreeMap<BaselineEntry, Option<f32>> = BTreeMap::new();
        for page in pages {
            for f in &page.findings {
                let measure = found.entry(key(&page.page, f, false)).or_default();
                *measure = worst(*measure, f.excess);
            }
        }
        Baseline {
            version: VERSION,
            run: Some(run),
            findings: found
                .into_iter()
                .map(|(entry, measure)| Recorded {
                    entry,
                    measure: measure
                        .map(|m| (m * 100.0).round() / 100.0)
                        .filter(|m| m.is_finite()),
                })
                .collect(),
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
        let legacy = self.legacy();
        let known: BTreeMap<&BaselineEntry, Option<f32>> = self
            .findings
            .iter()
            .map(|r| (&r.entry, if legacy { None } else { r.measure }))
            .collect();
        let mut now: BTreeMap<BaselineEntry, Option<f32>> = BTreeMap::new();
        for page in pages {
            for f in &page.findings {
                let measure = now.entry(key(&page.page, f, legacy)).or_default();
                *measure = worst(*measure, f.excess);
            }
        }
        let mut out = Comparison::default();
        let mut covered = HashSet::new();
        for (pi, page) in pages.iter().enumerate() {
            for (fi, f) in page.findings.iter().enumerate() {
                let k = key(&page.page, f, legacy);
                let Some(&was) = known.get(&k) else {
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
    pub fn update(path: &Path, pages: &[PageLayout], run: RunRecord) -> Result<()> {
        let mut fresh = Baseline::of(pages, run.clone());
        if !path.exists() {
            return fresh.write(path);
        }
        let old = Baseline::read(path)?;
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
        if !old.legacy() {
            let before: BTreeMap<&BaselineEntry, Option<f32>> =
                old.findings.iter().map(|r| (&r.entry, r.measure)).collect();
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
