//! Command line of the collector. The usual order is `discover`, `fetch`, `merge`, `build`.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write as _};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use android_app_signers::answers::{self, Answer};
use android_app_signers::base::{Base, is_package};
use android_app_signers::collect;
use android_app_signers::google::{GooglePlay, Limits};
use android_app_signers::merge::{Options, merge};
use android_app_signers::table::{self, Table};
use anyhow::{Context as _, Result, ensure};
use clap::{Args, Parser, Subcommand};

/// Exit code of `fetch` if Google Play stopped answering. What it has got is saved.
const STOPPED: u8 = 3;

/// Collects the signing certificates that Google Play shows for Android apps
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Directory with the list of apps
    #[arg(long, global = true, default_value = "signers")]
    base: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Write the names of apps to ask for
    Discover {
        /// Take the apps in the charts
        #[arg(long)]
        charts: bool,
        /// Take the apps that are in the list already
        #[arg(long)]
        known: bool,
        /// Take the apps in so many random files of the sitemap, or in `all`
        #[arg(long, value_name = "COUNT", value_parser = parse_count)]
        sitemap: Option<Count>,
        /// Countries of the charts
        #[arg(
            long,
            value_delimiter = ',',
            default_value = "us,gb,de,fr,es,it,pl,tr,ru,br,mx,ar,in,id,jp,kr,vn,eg,sa,ng"
        )]
        chart_countries: Vec<String>,
        #[command(flatten)]
        google: GoogleArgs,
        /// File for the names, one in each line
        #[arg(long)]
        out: PathBuf,
    },
    /// Ask Google Play about these apps, except those with an answer in the output file
    Fetch {
        /// File with the names, one in each line
        packages: PathBuf,
        #[command(flatten)]
        google: GoogleArgs,
        /// File to append the answers to
        #[arg(long)]
        out: PathBuf,
    },
    /// Put the answers into the list
    Merge {
        /// File with the answers
        answers: PathBuf,
        /// Installations that an app needs to get into the list
        #[arg(long, default_value_t = 10_000)]
        min_installs: u64,
        /// Replace the certificates of known apps too
        #[arg(long)]
        accept_changes: bool,
        /// File for the known apps with other certificates: name, old ones, new ones
        #[arg(long)]
        changes: Option<PathBuf>,
    },
    /// Check the list
    Check,
    /// Build the table without its signature
    Build {
        /// File for the table
        #[arg(long)]
        out: PathBuf,
    },
}

#[derive(Args)]
struct GoogleArgs {
    /// Countries to look for an app in, one after another
    #[arg(long, value_delimiter = ',', default_value = "us,de,in")]
    countries: Vec<String>,
    /// Limit for all requests through one proxy
    #[arg(long, default_value = "8")]
    requests_per_second: NonZeroU32,
    /// Requests through one proxy at the same time
    #[arg(long, default_value_t = 10)]
    workers: usize,
    /// Proxies to spread the requests over, with commas between them: http, https, socks5, or socks5h.
    /// Addresses with a password belong in the variable, because other users of the computer can see the
    /// arguments. By default, HTTPS_PROXY and ALL_PROXY count
    // They are checked later, because clap would repeat a malformed address in its error.
    #[arg(
        long,
        value_name = "URL",
        env = "SIGNERS_PROXY",
        hide_env_values = true,
        value_delimiter = ','
    )]
    proxy: Vec<String>,
}

impl GoogleArgs {
    fn open(&self) -> Result<GooglePlay> {
        // A variable that is set, but empty, is how a workflow passes on a secret that doesn't exist.
        let proxies = self.proxy.iter().map(|proxy| proxy.trim());
        let proxies: Vec<_> = proxies
            .filter(|it| !it.is_empty())
            .map(str::to_owned)
            .collect();
        let limits = Limits {
            requests_per_second: self.requests_per_second,
            workers: self.workers,
        };
        GooglePlay::new(&self.countries, limits, &proxies)
    }
}

#[derive(Clone, Copy)]
enum Count {
    All,
    Some(usize),
}

fn parse_count(text: &str) -> Result<Count, std::num::ParseIntError> {
    match text {
        "all" => Ok(Count::All),
        text => text.parse().map(Count::Some),
    }
}

#[tokio::main]
async fn main() -> Result<ExitCode> {
    let cli = Cli::parse();
    match cli.command {
        Command::Discover {
            charts,
            known,
            sitemap,
            chart_countries,
            google,
            out,
        } => {
            ensure!(
                charts || known || sitemap.is_some(),
                "name a source: --charts, --known, or --sitemap"
            );
            let store = google.open()?;
            // The most important ones come first, in case that Google stops answering.
            let mut packages = Vec::new();
            if charts {
                packages.extend(store.charts(&chart_countries).await?);
            }
            if known {
                packages.extend(Base::load(&cli.base)?.0.into_keys());
            }
            if let Some(count) = sitemap {
                let count = match count {
                    Count::All => None,
                    Count::Some(count) => Some(count),
                };
                packages.extend(store.sitemap(count).await?);
            }
            let mut file = BufWriter::new(create(&out)?);
            let mut seen = HashSet::new();
            for package in &packages {
                if seen.insert(package) {
                    writeln!(file, "{package}")?;
                }
            }
            file.flush()?;
            println!("{} apps to ask for", seen.len());
        }
        Command::Fetch {
            packages,
            google,
            out,
        } => return fetch(&packages, &google, &out).await,
        Command::Merge {
            answers,
            min_installs,
            accept_changes,
            changes,
        } => {
            let options = Options {
                min_installs,
                accept_changes,
            };
            let mut base = Base::load(&cli.base)?;
            let answers = answers::parse(&read(&answers)?)?;
            let report = merge(&mut base, answers, options)?;
            base.save(&cli.base)?;
            if let Some(path) = changes {
                let lines = report.changed.iter().map(|change| format!("{change}\n"));
                fs::write(&path, lines.collect::<String>())
                    .with_context(|| format!("write {}", path.display()))?;
            }
            println!("{report}; {} apps in the list", base.0.len());
        }
        Command::Check => println!("{} apps in the list", Base::load(&cli.base)?.0.len()),
        Command::Build { out } => {
            let base = Base::load(&cli.base)?;
            ensure!(!base.0.is_empty(), "the list is empty");
            let created = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
            let table = table::build(&base, created)?;
            let read = Table::parse(&table)?;
            for (package, signers) in &base.0 {
                ensure!(
                    read.find(package) == *signers,
                    "{package} is wrong in the table"
                );
            }
            fs::write(&out, &table).with_context(|| format!("write {}", out.display()))?;
            println!("{} apps, {} bytes", base.0.len(), table.len());
        }
    }
    Ok(ExitCode::SUCCESS)
}

async fn fetch(packages: &Path, google: &GoogleArgs, out: &Path) -> Result<ExitCode> {
    let old = if out.exists() {
        read(out)?
    } else {
        String::new()
    };
    let known = answers::parse(&old)?;
    let mut file = OpenOptions::new().create(true).append(true).open(out)?;
    // An interrupted run can leave a part of a line.
    let complete = old.rfind('\n').map_or(0, |end| end + 1);
    file.set_len(u64::try_from(complete)?)?;

    let known: HashSet<_> = known.into_iter().map(|line| line.package).collect();
    let packages = read(packages)?;
    let packages: Vec<_> = packages
        .lines()
        .filter(|package| !known.contains(*package))
        .map(str::to_owned)
        .collect();
    for package in &packages {
        ensure!(is_package(package), "{package:?} is not a package name");
    }
    eprintln!(
        "{} answers are there, {} to go",
        known.len(),
        packages.len()
    );

    let store = google.open()?;
    let start = Instant::now();
    let (mut done, mut found) = (0_usize, 0_usize);
    let outcome = collect::fetch(&store, &packages, store.workers(), |lines| {
        let is_found = |line: &&answers::Line| matches!(line.answer, Answer::Found { .. });
        let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
        file.write_all(text.as_bytes())?;
        let before = done / 10_000;
        done += lines.len();
        found += lines.iter().filter(is_found).count();
        if done / 10_000 > before {
            let seconds = start.elapsed().as_secs();
            eprintln!(
                "{done} of {} asked, {found} found, {seconds} s",
                packages.len()
            );
        }
        Ok(())
    })
    .await?;
    println!(
        "{} answers, {found} found, {} without an answer, {} s",
        outcome.answered,
        packages.len() - outcome.answered,
        start.elapsed().as_secs()
    );
    if outcome.stopped {
        eprintln!("Google Play stopped answering; run the command again to continue");
        return Ok(ExitCode::from(STOPPED));
    }
    Ok(ExitCode::SUCCESS)
}

fn create(path: &Path) -> Result<File> {
    File::create(path).with_context(|| format!("write {}", path.display()))
}

fn read(path: &Path) -> Result<String> {
    fs::read_to_string(path).with_context(|| format!("read {}", path.display()))
}
