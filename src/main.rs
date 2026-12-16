use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};

use cssdiff::baseline::RunRecord;
use cssdiff::config::Constraints;
use cssdiff::diff::{Options, Sources, diff_page};
use cssdiff::hashes::Hashes;
use cssdiff::layout::{self, Baseline, LayoutReport, Rule, Severity, Stress, Theme};
use cssdiff::page::{Source, base_prefix};
use cssdiff::report::{PageError, Report};
use cssdiff::tokens::{self, Category};
use cssdiff::{
    Device, Mode, Size, State, fonts, parallel, parallel_heaviest_first, property, site,
};

/// Compare the computed styles of every element of two versions of a page or
/// site, at every viewport, without a browser.
///
/// Exits 0 when identical, 1 when computed styles differ, 2 on error.
#[derive(Parser)]
#[command(
    version,
    args_conflicts_with_subcommands = true,
    subcommand_negates_reqs = true
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    /// HTML file, directory or `http://` server of the reference version
    #[arg(required_unless_present = "list_properties")]
    before: Option<String>,
    /// HTML file, directory or `http://` server of the changed version
    #[arg(required_unless_present = "list_properties")]
    after: Option<String>,
    /// Routes to fetch from both servers: `/path` values, or files listing one
    /// route per line (repeatable or comma separated)
    #[arg(short, long, value_delimiter = ',')]
    routes: Vec<String>,
    /// Seconds allowed per HTTP request
    #[arg(long, default_value_t = 30)]
    timeout: u64,
    /// Print the compared properties, one per line, and exit
    #[arg(long)]
    list_properties: bool,
    /// Viewport sizes, WIDTHxHEIGHT (repeatable or comma separated)
    #[arg(
        short,
        long = "viewport",
        value_delimiter = ',',
        default_value = "375x812,768x1024,1440x900"
    )]
    viewports: Vec<Size>,
    /// Only compare these properties (repeatable or comma separated)
    #[arg(short, long = "property", value_delimiter = ',')]
    properties: Vec<String>,
    /// Skip these properties (repeatable or comma separated)
    #[arg(short, long = "ignore", value_delimiter = ',')]
    ignore: Vec<String>,
    /// URL path prefix the site is served under (e.g. `/docs` when pages link
    /// `/docs/assets/app.css`)
    #[arg(short, long, default_value = "", value_parser = base_prefix)]
    base: String,
    /// Which values to compare
    #[arg(short, long, value_enum, default_value_t = Mode::Computed)]
    mode: Mode,
    /// Also compare with `:hover` forced on every element
    #[arg(long)]
    hover: bool,
    /// Also compare with `:focus` forced on every element
    #[arg(long)]
    focus: bool,
    /// Also compare with `:active` forced on every element
    #[arg(long)]
    active: bool,
    /// Print the report as JSON
    #[arg(long)]
    json: bool,
    /// Also compare where text wraps: line count and break positions
    #[arg(long)]
    lines: bool,
    /// Also compare the accessibility tree: each element's role, accessible
    /// name and states
    #[arg(long)]
    a11y: bool,
    /// Directory of font files (ttf, otf, woff, woff2) used when a page's own
    /// fonts are missing (repeatable)
    #[arg(long = "font-dir")]
    font_dirs: Vec<PathBuf>,
    /// Pages processed in parallel (default: number of CPUs)
    #[arg(short, long)]
    jobs: Option<usize>,
}

#[derive(Subcommand)]
enum Command {
    /// Report text that wraps or overflows badly, and boxes that overlap, are cut
    /// off, too small or misaligned, in one version of a site.
    ///
    /// Exits 0 when no error is found, 1 on errors, 2 on failure.
    Layout(Box<LayoutArgs>),
    /// List the spacing, type, colour, radius and shadow values a site uses,
    /// near-duplicates among them, and values off the design scale.
    ///
    /// Exits 1 when values are off the --scale, 0 otherwise, 2 on failure.
    Tokens(TokensArgs),
    /// Report what assistive technology announces wrong: controls without an
    /// accessible name, broken ARIA, page structure, CSS reordering.
    ///
    /// Exits 0 when no error is found, 1 on errors, 2 on failure.
    A11y(A11yArgs),
}

#[derive(clap::Args)]
struct A11yArgs {
    /// HTML file, directory or `http://` server
    #[arg(required_unless_present = "list_rules")]
    site: Option<String>,
    /// Routes to fetch from the server: `/path` values, or files listing one
    /// route per line (repeatable or comma separated)
    #[arg(short, long, value_delimiter = ',')]
    routes: Vec<String>,
    /// Seconds allowed per HTTP request
    #[arg(long, default_value_t = 30)]
    timeout: u64,
    /// URL path prefix the site is served under
    #[arg(short, long, default_value = "", value_parser = base_prefix)]
    base: String,
    /// The device the page is checked on
    #[arg(long, value_enum, default_value_t = Device::Desktop)]
    device: Device,
    /// Viewport sizes, WIDTHxHEIGHT (repeatable or comma separated) [default:
    /// 375x812,768x1024,1440x900; with --device mobile: 390x844,844x390]
    #[arg(short, long = "viewport", value_delimiter = ',')]
    viewports: Vec<Size>,
    /// Only apply these rules (repeatable or comma separated)
    #[arg(long = "rule", value_enum, value_delimiter = ',')]
    rules: Vec<Rule>,
    /// Skip these rules (repeatable or comma separated)
    #[arg(long = "ignore-rule", value_enum, value_delimiter = ',')]
    ignore_rules: Vec<Rule>,
    /// Only errors of these rules fail the run; errors of the others are still
    /// reported (repeatable or comma separated) [default: every rule]
    #[arg(long = "fail-on", value_enum, value_delimiter = ',')]
    fail_on: Vec<Rule>,
    /// Print every rule, its severity and the document it implements, and exit
    #[arg(long)]
    list_rules: bool,
    /// Print the accessibility tree instead: role, accessible name and states
    /// of every element a screen reader lists
    #[arg(long, conflicts_with_all = ["baseline", "write_baseline"])]
    tree: bool,
    /// Ignore the findings recorded in this file unless they got worse;
    /// report the ones that are gone or better
    #[arg(long, conflicts_with = "write_baseline")]
    baseline: Option<PathBuf>,
    /// With --baseline: rewrite it with this run's findings. Refused (exit 2)
    /// on a new or worse finding, or when this run checks less than the one
    /// that wrote it
    #[arg(long, requires = "baseline")]
    baseline_write: bool,
    /// Record the current findings in this file and exit 0; onto an existing
    /// file, refused like --baseline-write
    #[arg(long)]
    write_baseline: Option<PathBuf>,
    /// Scoped-style hash in class or `data-` attribute names, left out of
    /// baseline keys: `#` is the hash, `*` a kept part, e.g. `css-#`
    /// (repeatable or comma separated; added to the defaults)
    #[arg(long = "hash-class", value_delimiter = ',')]
    hash_classes: Vec<String>,
    /// Print the report as JSON
    #[arg(long)]
    json: bool,
    /// Pages processed in parallel (default: number of CPUs)
    #[arg(short, long)]
    jobs: Option<usize>,
}

#[derive(clap::Args)]
struct TokensArgs {
    /// HTML file, directory or `http://` server
    #[arg(required_unless_present = "census")]
    site: Option<String>,
    /// Report on the census files `layout --tokens-out` wrote instead of
    /// loading pages: each page once, at the viewports of its layout run
    /// (repeatable or comma separated)
    #[arg(long, value_delimiter = ',', conflicts_with_all = ["site", "routes", "viewports", "device"])]
    census: Vec<PathBuf>,
    /// Routes to fetch from the server: `/path` values, or files listing one
    /// route per line (repeatable or comma separated)
    #[arg(short, long, value_delimiter = ',')]
    routes: Vec<String>,
    /// Seconds allowed per HTTP request
    #[arg(long, default_value_t = 30)]
    timeout: u64,
    /// URL path prefix the site is served under
    #[arg(short, long, default_value = "", value_parser = base_prefix)]
    base: String,
    /// Viewport sizes, WIDTHxHEIGHT (repeatable or comma separated)
    #[arg(
        short,
        long = "viewport",
        value_delimiter = ',',
        default_value = "375x812,768x1024,1440x900"
    )]
    viewports: Vec<Size>,
    /// The device the page is styled for
    #[arg(long, value_enum, default_value_t = Device::Desktop)]
    device: Device,
    /// Only list these categories (repeatable or comma separated)
    #[arg(short, long = "category", value_enum, value_delimiter = ',')]
    categories: Vec<Category>,
    /// Allowed values: a JSON file mapping categories to CSS values
    /// (`{"spacing": ["4px", "0.5rem"]}`), or `site` for the custom
    /// properties the site defines on `:root`
    #[arg(long)]
    scale: Option<String>,
    /// Values listed per category in the text report (0: all)
    #[arg(long, default_value_t = 12)]
    top: usize,
    /// Ignore the findings recorded in this file unless they got worse;
    /// report the ones that are gone or better
    #[arg(long, conflicts_with = "write_baseline")]
    baseline: Option<PathBuf>,
    /// With --baseline: rewrite it with this run's findings. Refused (exit 2)
    /// on a new or worse finding, or when this run checks less than the one
    /// that wrote it
    #[arg(long, requires = "baseline")]
    baseline_write: bool,
    /// Record the current findings in this file and exit 0; onto an existing
    /// file, refused like --baseline-write
    #[arg(long)]
    write_baseline: Option<PathBuf>,
    /// Print the report as JSON
    #[arg(long)]
    json: bool,
    /// Pages processed in parallel (default: number of CPUs)
    #[arg(short, long)]
    jobs: Option<usize>,
}

#[derive(clap::Args)]
struct LayoutArgs {
    /// HTML file, directory or `http://` server
    #[arg(required_unless_present = "list_rules")]
    site: Option<String>,
    /// Routes to fetch from the server: `/path` values, or files listing one
    /// route per line (repeatable or comma separated)
    #[arg(short, long, value_delimiter = ',')]
    routes: Vec<String>,
    /// Seconds allowed per HTTP request
    #[arg(long, default_value_t = 30)]
    timeout: u64,
    /// URL path prefix the site is served under
    #[arg(short, long, default_value = "", value_parser = base_prefix)]
    base: String,
    /// The device the page is checked on
    #[arg(long, value_enum, default_value_t = Device::Desktop)]
    device: Device,
    /// Viewport sizes, WIDTHxHEIGHT (repeatable or comma separated) [default:
    /// 375x812,768x1024,1440x900; with --device mobile: 390x844,844x390]
    #[arg(
        short,
        long = "viewport",
        value_delimiter = ',',
        conflicts_with = "widths"
    )]
    viewports: Vec<Size>,
    /// Check every width of a range, `MIN..MAX` or `MIN..MAX:STEP` (e.g. `320..1440`)
    #[arg(short, long)]
    widths: Option<WidthRange>,
    /// Viewport height used with --widths
    #[arg(long, default_value_t = 900)]
    height: u32,
    /// Only apply these rules (repeatable or comma separated)
    #[arg(long = "rule", value_enum, value_delimiter = ',')]
    rules: Vec<Rule>,
    /// Skip these rules (repeatable or comma separated)
    #[arg(long = "ignore-rule", value_enum, value_delimiter = ',')]
    ignore_rules: Vec<Rule>,
    /// Only errors of these rules fail the run; errors of the others are still
    /// reported (repeatable or comma separated) [default: every rule]
    #[arg(long = "fail-on", value_enum, value_delimiter = ',')]
    fail_on: Vec<Rule>,
    /// Print every rule, its severity and the document it implements, and exit
    #[arg(long)]
    list_rules: bool,
    /// Also check contrast (and the --state states), focus-visible and
    /// focus-obscured in these themes: `dark` (prefers-color-scheme), or
    /// NAME:ATTRIBUTE=VALUE set on <html> (`dark:data-theme=dark`,
    /// `dark:class=dark`) (repeatable or comma separated)
    #[arg(long = "theme", value_delimiter = ',')]
    themes: Vec<Theme>,
    /// Interaction states forced on every element to recheck contrast, or
    /// `none` (repeatable or comma separated)
    #[arg(long = "state", value_delimiter = ',', default_value = "hover,focus")]
    states: Vec<StateArg>,
    /// Stress the page and report content it loses: overflow, overlap,
    /// clipping (repeatable or comma separated)
    #[arg(long, value_enum, value_delimiter = ',')]
    stress: Vec<Stress>,
    /// Pixels within which a finding is `uncertain` instead of an error:
    /// another engine's font rounding may decide either way
    #[arg(long, default_value_t = 2.0)]
    tolerance: f32,
    /// Longest single word reported as an orphan, in characters
    #[arg(long, default_value_t = 10)]
    orphan_chars: usize,
    /// Smallest width and height of a link, button or input, in pixels
    /// [default: 24; with --device mobile: 44]
    #[arg(long)]
    tap_size: Option<f32>,
    /// Largest offset between edges reported by near-align, in pixels
    #[arg(long, default_value_t = 4.0)]
    align_tolerance: f32,
    /// Longest average paragraph line before line-length reports it, in characters
    #[arg(long, default_value_t = 80)]
    max_line_chars: usize,
    /// Share of the viewport height that fixed and sticky bars may cover, in percent
    #[arg(long, default_value_t = 25.0)]
    sticky_max: f32,
    /// JSON file of the constraints the site declares: action rows, repeated
    /// actions, insets, single-line text, unique text, contrast exceptions
    /// (docs/config.md)
    #[arg(long)]
    config: Option<PathBuf>,
    /// Fail when contrast verified less than this percentage of the text it
    /// checked, on any page, theme and viewport class; also prints the coverage
    #[arg(long, value_parser = percent)]
    require_contrast_coverage: Option<f32>,
    /// Directory of font files (ttf, otf, woff, woff2) used when a page's own
    /// fonts are missing (repeatable)
    #[arg(long = "font-dir")]
    font_dirs: Vec<PathBuf>,
    /// Ignore the findings recorded in this file unless they got worse;
    /// report the ones that are gone or better
    #[arg(long, conflicts_with = "write_baseline")]
    baseline: Option<PathBuf>,
    /// With --baseline: rewrite it with this run's findings. Refused (exit 2)
    /// on a new or worse finding, or when this run checks less than the one
    /// that wrote it
    #[arg(long, requires = "baseline")]
    baseline_write: bool,
    /// Record the current findings in this file and exit 0; onto an existing
    /// file, refused like --baseline-write
    #[arg(long)]
    write_baseline: Option<PathBuf>,
    /// Scoped-style hash in class or `data-` attribute names, left out of
    /// baseline keys: `#` is the hash, `*` a kept part, e.g. `css-#`
    /// (repeatable or comma separated; added to the defaults)
    #[arg(long = "hash-class", value_delimiter = ',')]
    hash_classes: Vec<String>,
    /// Also write the values the checked pages render at each viewport to
    /// this file, for `cssdiff tokens --census`
    #[arg(long)]
    tokens_out: Option<PathBuf>,
    /// Print the report as JSON
    #[arg(long)]
    json: bool,
    /// Pages processed in parallel (default: number of CPUs)
    #[arg(short, long)]
    jobs: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, clap::ValueEnum)]
enum StateArg {
    Hover,
    Focus,
    Active,
    None,
}

#[derive(Clone, Copy)]
struct WidthRange {
    min: u32,
    max: u32,
    step: u32,
}

impl std::str::FromStr for WidthRange {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (range, step) = s.split_once(':').unwrap_or((s, "1"));
        let (min, max) = range
            .split_once("..")
            .ok_or_else(|| format!("widths must be MIN..MAX[:STEP], got {s:?}"))?;
        let parse = |v: &str| {
            v.trim()
                .parse::<u32>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or_else(|| format!("invalid width {v:?} in {s:?}"))
        };
        let (min, max, step) = (parse(min)?, parse(max)?, parse(step)?);
        if min > max {
            return Err(format!("{min} is larger than {max} in {s:?}"));
        }
        Ok(WidthRange { min, max, step })
    }
}

fn percent(s: &str) -> Result<f32, String> {
    s.trim_end_matches('%')
        .parse::<f32>()
        .ok()
        .filter(|p| (0.0..=100.0).contains(p))
        .ok_or_else(|| format!("expected a percentage from 0 to 100, got {s:?}"))
}

fn jobs(jobs: Option<usize>) -> usize {
    jobs.unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()))
}

fn font_context(dirs: &[PathBuf]) -> Result<Option<parley::FontContext>> {
    if dirs.is_empty() {
        return Ok(None);
    }
    fonts::context(dirs).map(Some)
}

/// `Some(origin)` when `arg` is a server URL.
fn server(arg: &str) -> Result<Option<url::Url>> {
    if arg.starts_with("https://") {
        bail!("https is not supported: point cssdiff at the server's http:// address");
    }
    if !arg.starts_with("http://") {
        return Ok(None);
    }
    let url = url::Url::parse(arg).map_err(|e| anyhow::anyhow!("invalid URL {arg}: {e}"))?;
    Ok(Some(url))
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Some(Command::Layout(args)) => run_layout(*args),
        Some(Command::Tokens(args)) => run_tokens(args),
        Some(Command::A11y(args)) => run_a11y(args),
        None => run(cli),
    };
    match result {
        Ok(true) => ExitCode::from(1),
        Ok(false) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("cssdiff: {e:#}");
            ExitCode::from(2)
        }
    }
}

fn run(cli: Cli) -> Result<bool> {
    let start = Instant::now();
    let known = property::all();
    if cli.list_properties {
        for p in &known {
            println!("{}", p.name);
        }
        return Ok(false);
    }
    let (Some(before), Some(after)) = (&cli.before, &cli.after) else {
        unreachable!("clap requires both paths");
    };
    for p in cli.properties.iter().chain(&cli.ignore) {
        if !known.iter().any(|k| k.name == p) {
            bail!("unknown or logical CSS longhand {p:?}");
        }
    }
    let properties: Vec<_> = known
        .into_iter()
        .filter(|p| cli.properties.is_empty() || cli.properties.iter().any(|q| q == p.name))
        .filter(|p| !cli.ignore.iter().any(|q| q == p.name))
        .collect();

    let states: Vec<State> = [
        (cli.hover, State::Hover),
        (cli.focus, State::Focus),
        (cli.active, State::Active),
    ]
    .into_iter()
    .filter_map(|(on, state)| on.then_some(state))
    .collect();

    let (plan, before, after) = match (server(before)?, server(after)?) {
        (Some(b), Some(a)) => {
            let routes = site::routes(&cli.routes)?;
            if routes.is_empty() {
                bail!("comparing servers needs --routes");
            }
            let agent = cssdiff::net::agent(std::time::Duration::from_secs(cli.timeout));
            (
                site::plan_routes(&routes),
                Source::Http {
                    origin: b,
                    agent: agent.clone(),
                },
                Source::Http { origin: a, agent },
            )
        }
        (None, None) => {
            if !cli.routes.is_empty() {
                bail!("--routes only applies to http:// servers");
            }
            let plan = site::plan(Path::new(before), Path::new(after))?;
            let dir = |root: &PathBuf| Source::Dir {
                root: root.clone(),
                base: cli.base.clone(),
            };
            let (b, a) = (dir(&plan.before_root), dir(&plan.after_root));
            (plan, b, a)
        }
        _ => bail!("compare two servers, or two local files or directories"),
    };
    let fonts = font_context(&cli.font_dirs)?;
    let sources = Sources {
        before: &before,
        after: &after,
        fonts: fonts.as_ref(),
    };
    let options = Options {
        viewports: &cli.viewports,
        properties: &properties,
        mode: cli.mode,
        states: &states,
        lines: cli.lines,
        a11y: cli.a11y,
    };
    let name = |i: usize| {
        let (b, a) = &plan.pairs[i];
        if b == a {
            b.display().to_string()
        } else {
            format!("{} → {}", b.display(), a.display())
        }
    };
    let results = parallel(plan.pairs.len(), jobs(cli.jobs), |i| {
        let (b, a) = &plan.pairs[i];
        diff_page(&sources, b, a, &options).map(|d| Report::page(name(i), d))
    });
    let (pages, errors) = split_errors(results, name);
    let report = Report {
        viewports: cli.viewports.iter().map(Size::to_string).collect(),
        pages,
        only_before: plan
            .only_before
            .iter()
            .map(|p| p.display().to_string())
            .collect(),
        only_after: plan
            .only_after
            .iter()
            .map(|p| p.display().to_string())
            .collect(),
        errors,
    };

    for page in &report.pages {
        for w in &page.warnings {
            eprintln!("warning: {}: {w}", page.page);
        }
    }
    print_errors(&report.errors);
    if cli.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print!("{}", report.to_text());
    }

    let elements: usize = report.pages.iter().map(|p| p.elements).sum();
    let changed: usize = report.pages.iter().map(|p| p.changes.len()).sum();
    eprintln!(
        "{} page(s) × {} viewport(s) × {} properties, {} elements: {} in {:.0?}",
        report.pages.len(),
        report.viewports.len(),
        properties.len(),
        elements,
        if report.has_differences() {
            format!("{changed} computed-style difference(s)")
        } else if report.errors.is_empty() {
            "identical".to_string()
        } else {
            "no difference in the pages checked".to_string()
        },
        start.elapsed()
    );
    fail_on_errors(&report.errors)?;
    Ok(report.has_differences())
}

fn split_errors<T>(
    results: Vec<Result<T>>,
    name: impl Fn(usize) -> String,
) -> (Vec<T>, Vec<PageError>) {
    let mut ok = Vec::new();
    let mut errors = Vec::new();
    for (i, result) in results.into_iter().enumerate() {
        match result {
            Ok(value) => ok.push(value),
            Err(e) => errors.push(PageError {
                page: name(i),
                error: format!("{e:#}"),
            }),
        }
    }
    (ok, errors)
}

fn print_errors(errors: &[PageError]) {
    for e in errors {
        eprintln!("error: {}: {}", e.page, e.error);
    }
}

fn fail_on_errors(errors: &[PageError]) -> Result<()> {
    if !errors.is_empty() {
        bail!("{} page(s) could not be checked", errors.len());
    }
    Ok(())
}

#[derive(serde::Serialize)]
struct WithErrors<'a, T> {
    #[serde(flatten)]
    report: &'a T,
    errors: &'a [PageError],
}

/// The pages of one site: a directory, a file or a server's routes.
fn one_site(
    site_arg: &str,
    routes: &[String],
    timeout: u64,
    base: &str,
) -> Result<(Source, Vec<PathBuf>)> {
    Ok(match server(site_arg)? {
        Some(origin) => {
            let routes = site::routes(routes)?;
            if routes.is_empty() {
                bail!("checking a server needs --routes");
            }
            let agent = cssdiff::net::agent(std::time::Duration::from_secs(timeout));
            (
                Source::Http { origin, agent },
                routes.into_iter().map(PathBuf::from).collect(),
            )
        }
        None => {
            if !routes.is_empty() {
                bail!("--routes only applies to an http:// server");
            }
            let (root, pages) = site::pages(Path::new(site_arg))?;
            (
                Source::Dir {
                    root,
                    base: base.to_string(),
                },
                pages,
            )
        }
    })
}

fn run_tokens(args: TokensArgs) -> Result<bool> {
    let start = Instant::now();
    let scale_file = match args.scale.as_deref() {
        None | Some("site") => None,
        Some(path) => Some(tokens::read_scale(Path::new(path))?),
    };
    let (census, checked, errors, viewports) = match &args.site {
        Some(site) => {
            let (census, checked, errors) = tokens_census(site, &args)?;
            let viewports = args.viewports.iter().map(Size::to_string).collect();
            (census, checked, errors, viewports)
        }
        None => {
            let (census, checked, viewports) = tokens::read_census(&args.census)?;
            (census, checked, Vec::new(), viewports)
        }
    };
    let scale = match (&args.scale, &scale_file) {
        (_, Some(file)) => Some(tokens::file_scale(&census, file)?),
        (Some(_), None) => Some(tokens::site_scale(&census)),
        (None, None) => None,
    };
    let categories: Vec<Category> = Category::ALL
        .into_iter()
        .filter(|c| args.categories.is_empty() || args.categories.contains(c))
        .collect();
    let mut report = tokens::report(&census, viewports, checked, &categories, scale.as_ref());
    let run = RunRecord {
        command: "tokens".into(),
        rules: categories.iter().map(|c| c.name().to_string()).collect(),
        viewports: report.viewports.clone(),
        ..RunRecord::default()
    };
    if let Some(path) = &args.write_baseline
        && errors.is_empty()
    {
        tokens::Baseline::update(path, &report, &run)?;
    }
    if let Some(path) = &args.baseline {
        let baseline = tokens::Baseline::read(path)?;
        refuse_dropped(path, &baseline.dropped(&run))?;
        if args.baseline_write && errors.is_empty() {
            tokens::Baseline::update(path, &report, &run)?;
        }
        baseline.apply(&mut report);
    }
    if args.json {
        let out = WithErrors {
            report: &report,
            errors: &errors,
        };
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        print!(
            "{}{}",
            report.to_text(args.top),
            PageError::to_text(&errors)
        );
    }
    let off = report.count(tokens::Kind::OffScale);
    eprintln!(
        "{} page(s) × {} viewport(s): {} value(s) off the scale, {} near-duplicate(s), {} fixed in {:.0?}",
        report.pages,
        report.viewports.len(),
        off,
        report.count(tokens::Kind::NearDuplicate),
        report.fixed.len(),
        start.elapsed()
    );
    fail_on_errors(&errors)?;
    Ok(args.write_baseline.is_none() && off > 0)
}

/// The census of the pages of `site`, how many were taken and the pages that failed.
fn tokens_census(site: &str, args: &TokensArgs) -> Result<(tokens::Census, usize, Vec<PageError>)> {
    let (source, pages) = one_site(site, &args.routes, args.timeout, &args.base)?;
    let results = parallel(pages.len(), jobs(args.jobs), |i| {
        tokens::census_page(&source, &pages[i], &args.viewports, None, args.device)
            .map(|(c, w)| (pages[i].display().to_string(), c, w))
    });
    let (checked, errors) = split_errors(results, |i| pages[i].display().to_string());
    let mut census = tokens::Census::default();
    let count = checked.len();
    for (page, c, warnings) in checked {
        for w in warnings {
            eprintln!("warning: {page}: {w}");
        }
        census.merge(tokens::Census::from_page(c));
    }
    print_errors(&errors);
    Ok((census, count, errors))
}

fn list_rules(a11y: bool) {
    println!(
        "{:<16} {:<8} {:<7} DESCRIPTION",
        "RULE", "SEVERITY", "CHROME"
    );
    for rule in Rule::ALL.into_iter().filter(|r| r.is_a11y() == a11y) {
        let agreement = rule.agreement();
        println!(
            "{:<16} {:<8} {:<7} {}\n{:<33} {}",
            rule.name(),
            rule.severity().name(),
            agreement.as_ref().map_or("-".into(), |a| a.percent()),
            rule.help(),
            "",
            if rule.from_config() {
                "declared in --config: see docs/config.md"
            } else {
                rule.source().unwrap_or("heuristic: no standard defines it")
            }
        );
        let chrome = match &agreement {
            Some(a) => format!(
                "agrees with Chrome on {} of {} {}",
                a.agreed, a.of, a.measure
            ),
            None => "not benchmarked against Chrome".into(),
        };
        println!("{:<33} {chrome}", "");
    }
    if !a11y {
        for stress in Stress::ALL {
            println!("--stress {:<16} {}", stress.name(), stress.source());
        }
    }
}

fn check_fail_on(fail_on: &[Rule], a11y: bool) -> Result<()> {
    if let Some(rule) = fail_on.iter().find(|r| r.is_a11y() != a11y) {
        let (owner, this) = if a11y {
            ("layout", "a11y")
        } else {
            ("a11y", "layout")
        };
        bail!(
            "--fail-on {}: `cssdiff {owner}` checks this rule, not `cssdiff {this}`",
            rule.name()
        );
    }
    Ok(())
}

fn run_layout(args: LayoutArgs) -> Result<bool> {
    if args.list_rules {
        list_rules(false);
        return Ok(false);
    }
    check_fail_on(&args.fail_on, false)?;
    let start = Instant::now();
    let site = args.site.as_deref().expect("clap requires the site");
    let (source, pages) = one_site(site, &args.routes, args.timeout, &args.base)?;
    let mobile = args.device == Device::Mobile;
    let viewports: Vec<Size> = match args.widths {
        Some(r) => (r.min..=r.max)
            .step_by(r.step as usize)
            .map(|width| Size {
                width,
                height: args.height,
            })
            .collect(),
        None if !args.viewports.is_empty() => args.viewports.clone(),
        None if mobile => vec![
            Size {
                width: 390,
                height: 844,
            },
            Size {
                width: 844,
                height: 390,
            },
        ],
        None => vec![
            Size {
                width: 375,
                height: 812,
            },
            Size {
                width: 768,
                height: 1024,
            },
            Size {
                width: 1440,
                height: 900,
            },
        ],
    };
    let mut options = layout::Options::new(
        Rule::ALL
            .into_iter()
            .filter(|r| !r.is_a11y())
            .filter(|r| args.rules.is_empty() || args.rules.contains(r))
            .filter(|r| !args.ignore_rules.contains(r))
            .collect(),
    );
    options.tolerance = args.tolerance;
    options.orphan_chars = args.orphan_chars;
    options.tap_size = args.tap_size.unwrap_or(if mobile { 44.0 } else { 24.0 });
    options.align_tolerance = args.align_tolerance;
    options.max_line_chars = args.max_line_chars;
    options.sticky_max = args.sticky_max;
    options.device = args.device;
    options.themes = args.themes.clone();
    options.states = args
        .states
        .iter()
        .filter_map(|s| match s {
            StateArg::Hover => Some(State::Hover),
            StateArg::Focus => Some(State::Focus),
            StateArg::Active => Some(State::Active),
            StateArg::None => None,
        })
        .collect();
    options.stress = args.stress.clone();
    options.census = args.tokens_out.is_some();
    if let Some(path) = &args.config {
        options.constraints = Constraints::read(path)?;
        options.constraints.check_selectors()?;
    }
    if args.require_contrast_coverage.is_some() && !options.rules.contains(&Rule::Contrast) {
        bail!("--require-contrast-coverage needs the contrast rule");
    }
    let run = RunRecord {
        command: "layout".into(),
        rules: names(&options.rules),
        fail_on: names(&args.fail_on),
        themes: options
            .themes
            .iter()
            .map(|t| t.name().to_string())
            .collect(),
        states: options
            .states
            .iter()
            .map(|s| s.name().to_string())
            .collect(),
        stress: options
            .stress
            .iter()
            .map(|s| s.name().to_string())
            .collect(),
        device: device_name(args.device),
        viewports: viewports.iter().map(Size::to_string).collect(),
        constraints: options.constraints.ids(),
    };
    let fonts = font_context(&args.font_dirs)?;
    let weights: Vec<u64> = pages.iter().map(|p| source.weight(p)).collect();
    let results = parallel_heaviest_first(&weights, jobs(args.jobs), |i| {
        layout::check_page(&source, &pages[i], &viewports, fonts.as_ref(), &options)
    });
    let (mut checked, errors) = split_errors(results, |i| pages[i].display().to_string());
    if let Some(path) = &args.tokens_out {
        tokens::CensusFile {
            version: tokens::CENSUS_VERSION,
            device: device_name(args.device),
            viewports: viewports.iter().map(Size::to_string).collect(),
            pages: checked.iter_mut().filter_map(|p| p.census.take()).collect(),
        }
        .write(path)?;
    }
    let output = Output {
        baseline: args.baseline.as_deref(),
        baseline_write: args.baseline_write,
        write_baseline: args.write_baseline.as_deref(),
        fail_on: &args.fail_on,
        json: args.json,
        run,
        coverage: args.require_contrast_coverage,
        hash_classes: &args.hash_classes,
    };
    output.report(checked, errors, &viewports, start)
}

fn names(rules: &[Rule]) -> Vec<String> {
    rules.iter().map(|r| r.name().to_string()).collect()
}

fn device_name(device: Device) -> String {
    use clap::ValueEnum;
    device
        .to_possible_value()
        .map(|v| v.get_name().to_string())
        .unwrap_or_default()
}

fn refuse_dropped(path: &Path, dropped: &[String]) -> Result<()> {
    if !dropped.is_empty() {
        bail!(
            "baseline {} was written by a run that checked more: this run drops {}",
            path.display(),
            dropped.join("; ")
        );
    }
    Ok(())
}

struct Output<'a> {
    baseline: Option<&'a Path>,
    baseline_write: bool,
    write_baseline: Option<&'a Path>,
    fail_on: &'a [Rule],
    json: bool,
    run: RunRecord,
    /// `--require-contrast-coverage`
    coverage: Option<f32>,
    hash_classes: &'a [String],
}

impl Output<'_> {
    fn report(
        &self,
        mut checked: Vec<layout::PageLayout>,
        failed: Vec<PageError>,
        viewports: &[Size],
        start: Instant,
    ) -> Result<bool> {
        layout::resolve_widths(&mut checked, viewports);
        let mut hashes = Hashes::new(self.hash_classes)?;
        let baseline = match self.baseline {
            Some(path) => {
                let baseline = Baseline::read(path, &hashes)?;
                hashes = baseline.hashes().clone();
                Some((path, baseline))
            }
            None => None,
        };
        if let Some(path) = self.write_baseline.filter(|p| p.exists()) {
            hashes = Baseline::read(path, &hashes)?.hashes().clone();
        }
        for f in checked.iter_mut().flat_map(|p| p.findings.iter_mut()) {
            f.anchor = hashes.normalise(&f.anchor);
            f.fingerprint = hashes.normalise(&f.fingerprint);
        }
        if let Some(path) = self.write_baseline
            && failed.is_empty()
        {
            Baseline::update(path, &checked, self.run.clone(), &hashes)?;
        }
        let comparison = match baseline {
            Some((path, baseline)) => {
                refuse_dropped(path, &baseline.dropped(&self.run))?;
                if !baseline.measured() {
                    eprintln!(
                        "warning: baseline {} records no measures: worse findings are not caught until it is rewritten with --baseline-write",
                        path.display()
                    );
                }
                let unanchored = baseline.unanchored();
                if unanchored > 0 && !self.baseline_write {
                    eprintln!(
                        "note: baseline {} knows {unanchored} finding(s) by structural path, which moves with unrelated edits: rewrite it with --baseline-write",
                        path.display()
                    );
                }
                if self.baseline_write && failed.is_empty() {
                    Baseline::update(path, &checked, self.run.clone(), &hashes)?;
                }
                Some(baseline.apply(&mut checked))
            }
            None => None,
        };
        let report = LayoutReport {
            viewports: viewports.iter().map(Size::to_string).collect(),
            pages: checked,
            fixed: comparison
                .as_ref()
                .map(|c| c.fixed.clone())
                .unwrap_or_default(),
            baseline: comparison,
        };
        for page in &report.pages {
            for w in &page.warnings {
                eprintln!("warning: {}: {w}", page.page);
            }
        }
        print_errors(&failed);
        if self.json {
            let out = WithErrors {
                report: &report,
                errors: &failed,
            };
            println!("{}", serde_json::to_string_pretty(&out)?);
        } else {
            print!("{}{}", report.to_text(), PageError::to_text(&failed));
            if self.coverage.is_some() {
                print!("{}", coverage_text(&report));
            }
        }
        let short: Vec<String> = match self.coverage {
            Some(min) => report
                .pages
                .iter()
                .flat_map(|p| p.coverage.iter().map(move |c| (p, c)))
                .filter(|(_, c)| c.percent() + 0.001 < min)
                .map(|(p, c)| {
                    format!(
                        "{}{} {}: {:.1}%",
                        p.page,
                        c.theme
                            .as_deref()
                            .map(|t| format!(" [{t}]"))
                            .unwrap_or_default(),
                        c.viewport_class,
                        c.percent()
                    )
                })
                .collect(),
            None => Vec::new(),
        };
        if let Some(min) = self.coverage
            && !short.is_empty()
        {
            eprintln!("contrast coverage under {min}%: {}", short.join(", "));
        }
        let errors = report.count(Severity::Error);
        let blocking = report
            .pages
            .iter()
            .flat_map(|p| &p.findings)
            .filter(|f| f.severity == Severity::Error)
            .filter(|f| self.fail_on.is_empty() || self.fail_on.contains(&f.rule))
            .count();
        let non_blocking = if self.fail_on.is_empty() {
            String::new()
        } else {
            format!(" ({} non-blocking)", errors - blocking)
        };
        let skipped: usize = report.pages.iter().map(|p| p.skipped.len()).sum();
        let partial: usize = report.pages.iter().map(|p| p.partial.len()).sum();
        let layouts: usize = report.pages.iter().map(|p| p.layouts).sum();
        eprintln!(
            "{} page(s) × {} viewport(s): {} error(s){}, {} warning(s), {} uncertain, {} unverified, {} skipped, {} partially checked, {} fixed; {} layouts in {:.0?}",
            report.pages.len(),
            viewports.len(),
            errors,
            non_blocking,
            report.count(Severity::Warning),
            report.count(Severity::Uncertain),
            report.count(Severity::Unverified),
            skipped,
            partial,
            report.fixed.len(),
            layouts,
            start.elapsed()
        );
        fail_on_errors(&failed)?;
        Ok(self.write_baseline.is_none() && (blocking > 0 || !short.is_empty()))
    }
}

fn coverage_text(report: &LayoutReport) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for page in &report.pages {
        for c in &page.coverage {
            let reasons: Vec<String> = c
                .reasons
                .iter()
                .filter(|(_, n)| **n > 0)
                .map(|(r, n)| format!("{r} {n}"))
                .collect();
            writeln!(
                out,
                "coverage: {}{} {}: {} of {} verified ({:.1}%){}{}{}",
                page.page,
                c.theme
                    .as_deref()
                    .map(|t| format!(" [{t}]"))
                    .unwrap_or_default(),
                c.viewport_class,
                c.verified,
                c.checked,
                c.percent(),
                if reasons.is_empty() {
                    String::new()
                } else {
                    format!(", unverified: {}", reasons.join(", "))
                },
                if c.exceptions.is_empty() {
                    String::new()
                } else {
                    format!(", {} by exception", c.exceptions.len())
                },
                if c.skipped == 0 {
                    String::new()
                } else {
                    format!(", {} skipped", c.skipped)
                }
            )
            .unwrap();
        }
    }
    out
}

fn run_a11y(args: A11yArgs) -> Result<bool> {
    if args.list_rules {
        list_rules(true);
        return Ok(false);
    }
    check_fail_on(&args.fail_on, true)?;
    let start = Instant::now();
    let site = args.site.as_deref().expect("clap requires the site");
    let (source, pages) = one_site(site, &args.routes, args.timeout, &args.base)?;
    let viewports = default_viewports(&args.viewports, args.device);
    if args.tree {
        return print_trees(&source, &pages, &viewports, &args);
    }
    let mut options = layout::Options::new(
        Rule::ALL
            .into_iter()
            .filter(|r| r.is_a11y())
            .filter(|r| args.rules.is_empty() || args.rules.contains(r))
            .filter(|r| !args.ignore_rules.contains(r))
            .collect(),
    );
    options.device = args.device;
    let run = RunRecord {
        command: "a11y".into(),
        rules: names(&options.rules),
        fail_on: names(&args.fail_on),
        device: device_name(args.device),
        viewports: viewports.iter().map(Size::to_string).collect(),
        ..RunRecord::default()
    };
    let results = parallel(pages.len(), jobs(args.jobs), |i| {
        cssdiff::a11y::check_page(&source, &pages[i], &viewports, &options)
    });
    let (checked, errors) = split_errors(results, |i| pages[i].display().to_string());
    let output = Output {
        baseline: args.baseline.as_deref(),
        baseline_write: args.baseline_write,
        write_baseline: args.write_baseline.as_deref(),
        fail_on: &args.fail_on,
        json: args.json,
        run,
        coverage: None,
        hash_classes: &args.hash_classes,
    };
    output.report(checked, errors, &viewports, start)
}

#[derive(serde::Serialize)]
struct PageTree {
    page: String,
    viewport: String,
    nodes: Vec<cssdiff::a11y::AxNode>,
}

fn print_trees(
    source: &cssdiff::page::Source,
    pages: &[PathBuf],
    viewports: &[Size],
    args: &A11yArgs,
) -> Result<bool> {
    let results = parallel(pages.len(), jobs(args.jobs), |i| {
        let mut page = cssdiff::page::Page::load_as(source, &pages[i], None, args.device)?;
        let mut out = Vec::new();
        for &size in viewports {
            page.resolve_at(size);
            out.push(PageTree {
                page: pages[i].display().to_string(),
                viewport: size.to_string(),
                nodes: cssdiff::a11y::tree(&page),
            });
        }
        anyhow::Ok(out)
    });
    let (trees, errors) = split_errors(results, |i| pages[i].display().to_string());
    let trees: Vec<PageTree> = trees.into_iter().flatten().collect();
    print_errors(&errors);
    if args.json {
        println!("{}", serde_json::to_string_pretty(&trees)?);
        fail_on_errors(&errors)?;
        return Ok(false);
    }
    for t in &trees {
        println!("{} ({})", t.page, t.viewport);
        for n in &t.nodes {
            let states = if n.states.is_empty() {
                String::new()
            } else {
                format!(" ({})", n.states.join(", "))
            };
            println!(
                "{}{} {:?}{}",
                "  ".repeat(n.depth + 1),
                n.role,
                n.name,
                states
            );
        }
    }
    print!("{}", PageError::to_text(&errors));
    fail_on_errors(&errors)?;
    Ok(false)
}

fn default_viewports(given: &[Size], device: Device) -> Vec<Size> {
    if !given.is_empty() {
        return given.to_vec();
    }
    let sizes: &[(u32, u32)] = match device {
        Device::Mobile => &[(390, 844), (844, 390)],
        Device::Desktop => &[(375, 812), (768, 1024), (1440, 900)],
    };
    sizes
        .iter()
        .map(|&(width, height)| Size { width, height })
        .collect()
}
