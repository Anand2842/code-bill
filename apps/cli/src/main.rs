//! DevMeter CLI. Local-first AI usage accounting and client billing.
//! No AI is used by this binary; all accounting is deterministic.

mod collect;
mod config;
mod costs;
mod dashboard;
mod invoice;
mod service;

use clap::{Parser, Subcommand};
use collect::{collect_all, load_catalogue, price_event};
use config::{Config, global_dir};
use devmeter_collectors::{all_collectors, generic};
use devmeter_core::{exact_to_minor, format_minor};
use devmeter_db::{Ledger, ProjectRow, SubscriptionRow, now_rfc3339};
use invoice::Basis;
use sha2::{Digest, Sha256};
use std::io::Read as _;
use std::path::{Path, PathBuf};

/// Maintainer Ed25519 public key for pricing catalogue verification.
/// The matching private key is held offline by the maintainer (see
/// pricing-catalogue/README and docs/RELEASE.md).
const PRICING_PUBKEY_HEX: &str = "401537d50c45fe267408022c4c7e5b5dc7fdfbfb438e54ef849847d6885a1050";
const DEFAULT_PRICING_MANIFEST_URL: &str =
    "https://raw.githubusercontent.com/Anand2842/code-bill/main/pricing-catalogue/manifest.json";

#[derive(Parser, Debug)]
#[command(
    name = "devmeter",
    version,
    about = "DevMeter — local-first AI usage accounting and client billing"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Initialize global runtime (if needed) and register current repository.
    Init {
        #[arg(long)]
        project_name: Option<String>,
        #[arg(long)]
        client: Option<String>,
        #[arg(long)]
        currency: Option<String>,
        /// Register as internal (non-billable) project.
        #[arg(long)]
        internal: bool,
        /// Skip initial historical collection.
        #[arg(long)]
        no_collect: bool,
    },
    /// Init + install background service (LaunchAgent/systemd/scheduled task).
    Setup {
        #[arg(long)]
        project_name: Option<String>,
        #[arg(long)]
        client: Option<String>,
        #[arg(long)]
        currency: Option<String>,
    },
    /// Runtime, collector, pricing and project status.
    Status,
    /// Diagnose database, collectors, paths, pricing signature, service.
    Doctor,
    /// Detect installed coding agents and their data sources.
    Discover,
    /// Incremental collection from all detected agents.
    Collect {
        #[arg(long)]
        agent: Option<String>,
    },
    /// Watch agent data sources and collect continuously (foreground).
    Watch {
        /// Poll interval in seconds (file watcher also triggers sooner).
        #[arg(long, default_value = "15")]
        interval: u64,
    },
    /// What AI usage cost you per client (default: this month).
    Costs {
        /// Month as YYYY-MM.
        #[arg(long, conflicts_with_all = ["from", "to"])]
        month: Option<String>,
        /// First day (YYYY-MM-DD).
        #[arg(long, requires = "to")]
        from: Option<String>,
        /// Last day, inclusive (YYYY-MM-DD).
        #[arg(long, requires = "from")]
        to: Option<String>,
    },
    /// Token and cost totals.
    Usage {
        #[arg(long, conflicts_with_all = ["month", "from_date"])]
        today: bool,
        #[arg(long, conflicts_with = "from_date")]
        month: bool,
        #[arg(long = "from", conflicts_with_all = ["today", "month"])]
        from_date: Option<String>,
        #[arg(long = "to")]
        to_date: Option<String>,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        client: Option<String>,
    },
    /// Grouped usage breakdown.
    Breakdown {
        #[arg(long, default_value = "agent")]
        by: String,
        #[arg(long)]
        project: Option<String>,
    },
    /// Project management.
    Projects {
        #[command(subcommand)]
        sub: ProjectsCmd,
    },
    /// Client management.
    Clients {
        #[command(subcommand)]
        sub: ClientsCmd,
    },
    /// Pricing catalogue management.
    Pricing {
        #[command(subcommand)]
        sub: PricingCmd,
    },
    /// Subscription recording and allocation.
    Subscription {
        #[command(subcommand)]
        sub: SubscriptionCmd,
    },
    /// Client billing invoices.
    Invoice {
        #[command(subcommand)]
        sub: InvoiceCmd,
    },
    /// Export a project's ledger to .devmeter/ (usage.jsonl, summary.json, CSV).
    Export {
        #[arg(long)]
        project: Option<String>,
    },
    /// Re-scan sources, dedupe, report discrepancies.
    Reconcile {
        #[arg(long)]
        all: bool,
    },
    /// Start the local web dashboard.
    Dashboard {
        #[arg(long)]
        port: Option<u16>,
    },
    /// Ingest canonical usage events (generic JSONL).
    Ingest {
        #[arg(long, default_value = "jsonl")]
        format: String,
        #[arg(long)]
        file: Option<PathBuf>,
        #[arg(long)]
        stdin: bool,
        #[arg(long)]
        project: Option<String>,
    },
    /// Verify .devmeter config for this repo + print attribution diagnostics.
    Assign {
        /// Agent id of events to assign (e.g. claude-code).
        #[arg(long)]
        agent: String,
        /// Source event id (message/response id).
        #[arg(long = "event")]
        event_id: String,
        /// Project name or root path to assign to.
        #[arg(long)]
        project: String,
    },
    /// Backup the global ledger (SQLite VACUUM INTO).
    Backup {
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Restore the global ledger from a backup file.
    Restore {
        #[arg(long)]
        from: PathBuf,
    },
    /// Remove background service; --purge also deletes ~/.devmeter (requires --yes).
    Uninstall {
        #[arg(long)]
        purge: bool,
        #[arg(long, requires = "purge")]
        yes: bool,
    },
}

#[derive(Subcommand, Debug)]
enum ProjectsCmd {
    /// List registered projects.
    List,
    /// Register a project directory.
    Add {
        #[arg(long)]
        path: Option<PathBuf>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        client: Option<String>,
        #[arg(long)]
        currency: Option<String>,
        #[arg(long)]
        internal: bool,
    },
}

#[derive(Subcommand, Debug)]
enum ClientsCmd {
    List,
    Add {
        name: String,
        #[arg(long)]
        email: Option<String>,
        #[arg(long)]
        currency: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
enum PricingCmd {
    Status,
    Check,
    Update,
    History,
    Verify,
}

#[derive(Subcommand, Debug)]
enum SubscriptionCmd {
    Add {
        #[arg(long)]
        provider: String,
        #[arg(long)]
        plan: String,
        /// Amount in major units (e.g. 4800.00), converted to minor.
        #[arg(long)]
        amount: String,
        #[arg(long, default_value = "USD")]
        currency: String,
        #[arg(long, default_value = "monthly")]
        interval: String,
        #[arg(long = "payment-date")]
        payment_date: String,
        #[arg(long = "period-start")]
        period_start: String,
        #[arg(long = "period-end")]
        period_end: String,
        #[arg(long, default_value = "0")]
        tax: String,
        #[arg(long)]
        renewal: Option<String>,
        #[arg(long, default_value = "usage_weighted")]
        method: String,
    },
    List,
    Allocate {
        /// Subscription id (default: allocate all).
        #[arg(long)]
        subscription: Option<String>,
        /// usage_weighted or equal (default: the subscription's own method).
        #[arg(long)]
        method: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
enum InvoiceCmd {
    /// Preview amounts without writing anything.
    Preview {
        #[arg(long)]
        project: String,
        #[arg(long)]
        from: String,
        #[arg(long)]
        to: String,
        #[arg(long = "markup-bp")]
        markup_bp: Option<i64>,
        #[arg(long = "tax-bp")]
        tax_bp: Option<i64>,
        /// Charge your real cost, or API prices for all usage.
        #[arg(long, value_enum, default_value = "cost")]
        basis: Basis,
    },
    /// Create a DRAFT invoice and render PDF/CSV. Finalize explicitly.
    Generate {
        #[arg(long)]
        project: String,
        #[arg(long)]
        from: String,
        #[arg(long)]
        to: String,
        #[arg(long = "markup-bp")]
        markup_bp: Option<i64>,
        #[arg(long = "tax-bp")]
        tax_bp: Option<i64>,
        /// Charge your real cost, or API prices for all usage.
        #[arg(long, value_enum, default_value = "cost")]
        basis: Basis,
    },
    /// Finalize a draft: immutable, marks its events as invoiced.
    Finalize {
        id: String,
    },
    List,
    Show {
        id: String,
    },
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .init();
    let cli = Cli::parse();
    let code = match run(cli) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("error: {e:#}");
            1
        }
    };
    std::process::exit(code);
}

fn open_ledger() -> anyhow::Result<Ledger> {
    Config::ensure_global_layout()?;
    let ledger = Ledger::open(&Config::db_path())?;
    collect::upgrade_legacy_costs(&ledger, &load_catalogue(&Config::load()))?;
    Ok(ledger)
}

fn git_root(start: &Path) -> Option<PathBuf> {
    let mut cur = Some(start.to_path_buf());
    while let Some(d) = cur {
        if d.join(".git").exists() {
            return Some(d);
        }
        cur = d.parent().map(|p| p.to_path_buf());
    }
    None
}

fn register_current_project(
    ledger: &Ledger,
    cfg: &Config,
    project_name: Option<&str>,
    client: Option<&str>,
    currency: Option<&str>,
    internal: bool,
) -> anyhow::Result<ProjectRow> {
    let cwd = std::env::current_dir()?;
    let root = git_root(&cwd).unwrap_or(cwd);
    let name = project_name.map(str::to_string).unwrap_or_else(|| {
        root.file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "project".into())
    });
    let cur = currency.unwrap_or(&cfg.default_currency).to_string();
    let client_id = match client {
        Some(cname) => {
            let c = ledger.upsert_client(cname, None, &cur)?;
            Some(c.id)
        }
        None => None,
    };
    let proj = ledger.upsert_project(
        &root.to_string_lossy(),
        &name,
        &cur,
        internal,
        client_id.as_deref(),
    )?;
    // Project-local config + export dir + gitignore.
    let dm = root.join(".devmeter");
    std::fs::create_dir_all(dm.join("exports"))?;
    let pcfg = format!(
        "# DevMeter project config (local accounting export, not secrets)\nproject_id = \"{}\"\nroot_path = \"{}\"\ncurrency = \"{}\"\n",
        proj.id,
        proj.root_path.replace('\\', "\\\\"),
        cur
    );
    std::fs::write(dm.join("config.toml"), pcfg)?;
    let gi = root.join(".gitignore");
    let ignore_block = "\n# DevMeter local accounting exports\n.devmeter/usage.jsonl\n.devmeter/summary.json\n.devmeter/exports/\n";
    let existing = std::fs::read_to_string(&gi).unwrap_or_default();
    if !existing.contains(".devmeter/usage.jsonl") {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&gi)?;
        use std::io::Write as _;
        f.write_all(ignore_block.as_bytes())?;
    }
    Ok(proj)
}

fn period_bounds(
    today: bool,
    month: bool,
    from: Option<&str>,
    to: Option<&str>,
) -> (String, String) {
    use chrono::{Datelike, Duration, NaiveDate, Utc};
    let today_d = Utc::now().date_naive();
    let fmt = |d: NaiveDate| format!("{}T00:00:00Z", d.format("%Y-%m-%d"));
    if today {
        return (fmt(today_d), fmt(today_d + Duration::days(1)));
    }
    if month {
        let first = NaiveDate::from_ymd_opt(today_d.year(), today_d.month(), 1).unwrap();
        let next = if today_d.month() == 12 {
            NaiveDate::from_ymd_opt(today_d.year() + 1, 1, 1).unwrap()
        } else {
            NaiveDate::from_ymd_opt(today_d.year(), today_d.month() + 1, 1).unwrap()
        };
        return (fmt(first), fmt(next));
    }
    let f = from
        .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
        .unwrap_or(today_d);
    let t = to
        .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
        .unwrap_or(today_d + Duration::days(1));
    (fmt(f), fmt(t))
}

fn money(minor: i64, currency: &str) -> String {
    format!("{} {}", currency, format_minor(minor, 2))
}

fn parse_major_minor(s: &str) -> anyhow::Result<i64> {
    // "4800", "4800.00", "19.99" -> minor, exact (no float).
    let s = s.trim();
    let (whole, frac) = match s.split_once('.') {
        Some((w, f)) => (w, f),
        None => (s, ""),
    };
    let neg = whole.starts_with('-');
    let w: i64 = whole.trim_start_matches('-').parse().unwrap_or(0);
    let mut f = frac.to_string();
    while f.len() < 2 {
        f.push('0');
    }
    f.truncate(2);
    let fv: i64 = if f.is_empty() {
        0
    } else {
        f.parse().unwrap_or(0)
    };
    let v = w * 100 + fv;
    Ok(if neg { -v } else { v })
}

fn run(cli: Cli) -> anyhow::Result<()> {
    match cli.cmd {
        Cmd::Init {
            project_name,
            client,
            currency,
            internal,
            no_collect,
        } => cmd_init(
            project_name.as_deref(),
            client.as_deref(),
            currency.as_deref(),
            internal,
            no_collect,
        ),
        Cmd::Setup {
            project_name,
            client,
            currency,
        } => {
            cmd_init(
                project_name.as_deref(),
                client.as_deref(),
                currency.as_deref(),
                false,
                false,
            )?;
            let msg = service::install_service()?;
            println!("{msg}");
            println!(
                "Background collector installed. Dashboard: http://127.0.0.1:{}",
                Config::load().dashboard_port
            );
            Ok(())
        }
        Cmd::Status => cmd_status(),
        Cmd::Doctor => cmd_doctor(),
        Cmd::Discover => cmd_discover(),
        Cmd::Collect { agent } => {
            let ledger = open_ledger()?;
            let cfg = Config::load();
            let cat = load_catalogue(&cfg);
            maybe_daily_pricing_check(&ledger, &cfg);
            let rep = collect_all(&ledger, &cfg, &cat, agent.as_deref());
            print_collect_report(&rep);
            Ok(())
        }
        Cmd::Watch { interval } => cmd_watch(interval),
        Cmd::Costs { month, from, to } => cmd_costs(month, from.zip(to)),
        Cmd::Usage {
            today,
            month,
            from_date,
            to_date,
            project,
            client,
        } => cmd_usage(
            today,
            month,
            from_date.as_deref(),
            to_date.as_deref(),
            project.as_deref(),
            client.as_deref(),
        ),
        Cmd::Breakdown { by, project } => {
            let ledger = open_ledger()?;
            let cfg = Config::load();
            let pid = match &project {
                Some(name) => Some(find_project(&ledger, name)?.id),
                None => None,
            };
            for (key, events, inp, outp, usd) in ledger.breakdown_by(&by, pid.as_deref())? {
                let conv = invoice::to_currency(&cfg, usd, &cfg.default_currency);
                println!(
                    "{:<28} events={:<8} input={:<12} output={:<12} API-equiv=USD {} ({})",
                    key,
                    events,
                    inp,
                    outp,
                    format_minor(usd, 2),
                    money(conv, &cfg.default_currency)
                );
            }
            Ok(())
        }
        Cmd::Projects { sub } => match sub {
            ProjectsCmd::List => {
                let ledger = open_ledger()?;
                for p in ledger.list_projects()? {
                    let s = ledger.summary(Some(&p.id), None, None, None, false)?;
                    println!(
                        "{}  {}  [{}] events={} api-equiv USD {}",
                        p.name,
                        p.root_path,
                        p.status,
                        s.events,
                        format_minor(s.api_equivalent_usd_minor, 2)
                    );
                }
                Ok(())
            }
            ProjectsCmd::Add {
                path,
                name,
                client,
                currency,
                internal,
            } => {
                let ledger = open_ledger()?;
                let cfg = Config::load();
                let root = path.unwrap_or_else(|| std::env::current_dir().unwrap());
                let pname = name.unwrap_or_else(|| {
                    root.file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "project".into())
                });
                let cur = currency.unwrap_or_else(|| cfg.default_currency.clone());
                let cid = match &client {
                    Some(cn) => Some(ledger.upsert_client(cn, None, &cur)?.id),
                    None => None,
                };
                let p = ledger.upsert_project(
                    &root.to_string_lossy(),
                    &pname,
                    &cur,
                    internal,
                    cid.as_deref(),
                )?;
                println!("registered {} ({}) id={}", p.name, p.root_path, p.id);
                Ok(())
            }
        },
        Cmd::Clients { sub } => match sub {
            ClientsCmd::List => {
                let ledger = open_ledger()?;
                for c in ledger.list_clients()? {
                    println!(
                        "{}  <{}>  {}",
                        c.name,
                        c.email.as_deref().unwrap_or("-"),
                        c.billing_currency
                    );
                }
                Ok(())
            }
            ClientsCmd::Add {
                name,
                email,
                currency,
            } => {
                let ledger = open_ledger()?;
                let cfg = Config::load();
                let cur = currency.unwrap_or_else(|| cfg.default_currency.clone());
                let c = ledger.upsert_client(&name, email.as_deref(), &cur)?;
                println!("client {} id={}", c.name, c.id);
                Ok(())
            }
        },
        Cmd::Pricing { sub } => match sub {
            PricingCmd::Status => cmd_pricing_status(),
            PricingCmd::Check => cmd_pricing_check(),
            PricingCmd::Update => cmd_pricing_update(),
            PricingCmd::History => cmd_pricing_history(),
            PricingCmd::Verify => cmd_pricing_verify(),
        },
        Cmd::Subscription { sub } => match sub {
            SubscriptionCmd::Add {
                provider,
                plan,
                amount,
                currency,
                interval,
                payment_date,
                period_start,
                period_end,
                tax,
                renewal,
                method,
            } => {
                let ledger = open_ledger()?;
                let sub = SubscriptionRow {
                    id: devmeter_db::new_id(),
                    provider: devmeter_db::subscription_provider(&provider),
                    plan_name: plan,
                    amount_minor: parse_major_minor(&amount)?,
                    currency,
                    interval_label: interval,
                    payment_date,
                    period_start,
                    period_end,
                    tax_minor: parse_major_minor(&tax)?,
                    renewal_date: renewal,
                    allocation_method: method,
                    created_at: now_rfc3339(),
                };
                ledger.add_subscription(&sub)?;
                let _ = ledger.audit("subscription", &sub.id, "add", &sub.provider);
                println!(
                    "subscription {} {} {} period {}..{} id={}",
                    sub.provider,
                    money(sub.amount_minor, &sub.currency),
                    sub.plan_name,
                    sub.period_start,
                    sub.period_end,
                    sub.id
                );
                println!("see what it costs per client: devmeter costs");
                Ok(())
            }
            SubscriptionCmd::List => {
                let ledger = open_ledger()?;
                for s in ledger.list_subscriptions()? {
                    let allocs = ledger.allocations_for(&s.id)?;
                    let total_alloc: i64 = allocs.iter().map(|a| a.1).sum();
                    println!(
                        "{} {} {} {}..{} allocated={} {}",
                        s.provider,
                        s.plan_name,
                        money(s.amount_minor, &s.currency),
                        s.period_start,
                        s.period_end,
                        money(total_alloc, &s.currency),
                        s.id
                    );
                }
                Ok(())
            }
            SubscriptionCmd::Allocate {
                subscription,
                method,
            } => cmd_allocate(subscription.as_deref(), method.as_deref()),
        },
        Cmd::Invoice { sub } => match sub {
            InvoiceCmd::Preview {
                project,
                from,
                to,
                markup_bp,
                tax_bp,
                basis,
            } => cmd_invoice_preview(&project, &from, &to, markup_bp, tax_bp, basis, false),
            InvoiceCmd::Generate {
                project,
                from,
                to,
                markup_bp,
                tax_bp,
                basis,
            } => cmd_invoice_preview(&project, &from, &to, markup_bp, tax_bp, basis, true),
            InvoiceCmd::Finalize { id } => cmd_invoice_finalize(&id),
            InvoiceCmd::List => {
                let ledger = open_ledger()?;
                for inv in ledger.list_invoices()? {
                    println!(
                        "{} {} {} {} total={}",
                        inv.number,
                        inv.status,
                        inv.period_start,
                        inv.period_end,
                        money(inv.total_minor, &inv.currency)
                    );
                }
                Ok(())
            }
            InvoiceCmd::Show { id } => {
                let ledger = open_ledger()?;
                let inv = ledger
                    .get_invoice(&id)?
                    .ok_or_else(|| anyhow::anyhow!("invoice not found: {id}"))?;
                let snap = ledger
                    .invoice_snapshot(&inv.id)?
                    .unwrap_or_else(|| "{}".into());
                println!("{{\"invoice\":{}}}", serde_json::to_string(&inv)?);
                println!("snapshot: {snap}");
                Ok(())
            }
        },
        Cmd::Export { project } => cmd_export(project.as_deref()),
        Cmd::Reconcile { all } => {
            let _ = all;
            let ledger = open_ledger()?;
            let cfg = Config::load();
            let cat = load_catalogue(&cfg);
            let before = ledger.count_events()?;
            let rep = collect_all(&ledger, &cfg, &cat, None);
            let after = ledger.count_events()?;
            println!(
                "reconcile: before={before} after={after} inserted={} duplicates={} malformed={}",
                rep.inserted, rep.duplicates, rep.skipped_malformed
            );
            print_collect_report(&rep);
            Ok(())
        }
        Cmd::Dashboard { port } => {
            let cfg = Config::load();
            let cat = load_catalogue(&cfg);
            let p = port.unwrap_or(cfg.dashboard_port);
            let ledger = open_ledger()?;
            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(dashboard::serve(ledger, cfg, cat.version, p))?;
            Ok(())
        }
        Cmd::Ingest {
            format,
            file,
            stdin,
            project,
        } => cmd_ingest(&format, file.as_deref(), stdin, project.as_deref()),
        Cmd::Assign {
            agent,
            event_id,
            project,
        } => {
            let ledger = open_ledger()?;
            let p = find_project(&ledger, &project)?;
            ledger.assign_event_project(&agent, &event_id, &p.id)?;
            println!("assigned {agent} event {event_id} -> {}", p.name);
            Ok(())
        }
        Cmd::Backup { out } => {
            let ledger = open_ledger()?;
            let dest = out.unwrap_or_else(|| {
                global_dir().join("data/backups").join(format!(
                    "devmeter-{}.db",
                    chrono::Utc::now().format("%Y%m%d-%H%M%S")
                ))
            });
            ledger.backup_to(&dest)?;
            println!("backup written: {}", dest.display());
            Ok(())
        }
        Cmd::Restore { from } => {
            if !from.exists() {
                anyhow::bail!("backup file not found: {}", from.display());
            }
            let dest = Config::db_path();
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)?;
            }
            // Copy via temp then rename for safety.
            let tmp = dest.with_extension("restore.tmp");
            std::fs::copy(&from, &tmp)?;
            std::fs::rename(&tmp, &dest)?;
            // WAL sidecars from the old DB must not linger.
            for suf in ["-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{}{}", dest.display(), suf));
            }
            let ledger = Ledger::open(&dest)?;
            let check = ledger.integrity_check()?;
            println!("restored from {} (integrity: {})", from.display(), check);
            Ok(())
        }
        Cmd::Uninstall { purge, yes } => {
            let _ = yes;
            let msg = service::uninstall_service()?;
            println!("{msg}");
            if purge {
                let g = global_dir();
                std::fs::remove_dir_all(&g)?;
                println!("removed {}", g.display());
            } else {
                println!(
                    "global data kept at {}. Use --purge --yes to delete it.",
                    global_dir().display()
                );
                println!("Project .devmeter/ folders were left untouched.");
            }
            Ok(())
        }
    }
}

fn find_project(ledger: &Ledger, name_or_path: &str) -> anyhow::Result<ProjectRow> {
    if let Some(p) = ledger.project_by_path(name_or_path)? {
        return Ok(p);
    }
    let projects = ledger.list_projects()?;
    if let Some(p) = projects.iter().find(|p| p.name == name_or_path) {
        return Ok(p.clone());
    }
    if let Ok(canon) = std::fs::canonicalize(name_or_path) {
        if let Some(p) = ledger.project_by_path(&canon.to_string_lossy())? {
            return Ok(p);
        }
    }
    anyhow::bail!("project not found: {name_or_path} (see `devmeter projects list`)")
}

fn print_collect_report(rep: &collect::CollectReport) {
    println!(
        "collect: inserted={} updated={} duplicates_skipped={} malformed_skipped={} sources={}",
        rep.inserted, rep.updated, rep.duplicates, rep.skipped_malformed, rep.sources_scanned
    );
    for (agent, n) in &rep.per_agent {
        println!("  {agent}: +{n}");
    }
    for w in rep.warnings.iter().take(10) {
        println!("  warning: {w}");
    }
    if rep.warnings.len() > 10 {
        println!("  ... and {} more warnings", rep.warnings.len() - 10);
    }
}

fn cmd_init(
    project_name: Option<&str>,
    client: Option<&str>,
    currency: Option<&str>,
    internal: bool,
    no_collect: bool,
) -> anyhow::Result<()> {
    Config::ensure_global_layout()?;
    let ledger = open_ledger()?;
    let cfg = Config::load();
    println!("global runtime: {}", global_dir().display());
    println!(
        "detected pricing catalogue: {}",
        load_catalogue(&cfg).version
    );
    cmd_discover()?;
    let proj = register_current_project(&ledger, &cfg, project_name, client, currency, internal)?;
    let _ = ledger.audit("project", &proj.id, "register", &proj.root_path);
    println!("project registered: {} ({})", proj.name, proj.root_path);
    if !no_collect {
        let cat = load_catalogue(&cfg);
        let rep = collect_all(&ledger, &cfg, &cat, None);
        print_collect_report(&rep);
    }
    println!("done. Try: devmeter status | devmeter usage --today | devmeter dashboard");
    Ok(())
}

fn cmd_discover() -> anyhow::Result<()> {
    for c in all_collectors() {
        let d = c.detect()?;
        let ver = d.version.as_deref().unwrap_or("-");
        let dir = d
            .data_dir
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "-".into());
        println!(
            "{:<14} detected={:<5} version={:<12} sources={:<5} {} ({})",
            c.id(),
            if d.detected { "yes" } else { "no" },
            ver,
            d.source_count,
            d.note,
            dir
        );
    }
    Ok(())
}

fn cmd_status() -> anyhow::Result<()> {
    Config::ensure_global_layout()?;
    let ledger = open_ledger()?;
    let cfg = Config::load();
    let cat = load_catalogue(&cfg);
    let total = ledger.summary(None, None, None, None, false)?;
    let unbilled = ledger.summary(None, None, None, None, true)?;
    println!("DevMeter status");
    println!("  global dir:      {}", global_dir().display());
    println!(
        "  database:        {} ({} events)",
        Config::db_path().display(),
        total.events
    );
    println!(
        "  pricing:         catalogue {} ({})",
        cat.version, cat.source
    );
    println!("  service:         {}", service::service_status());
    println!("  projects:        {}", ledger.list_projects()?.len());
    println!(
        "  usage:           input={} output={} cache_read={} api_equivalent USD {}",
        total.input_tokens,
        total.output_tokens,
        total.cache_read_tokens,
        format_minor(total.api_equivalent_usd_minor, 2)
    );
    println!(
        "  unbilled:        {} events, USD {}",
        unbilled.events,
        format_minor(unbilled.api_equivalent_usd_minor, 2)
    );
    println!(
        "  needs attention: unpriced={} incomplete={} unassigned={}",
        total.unpriced_events,
        total.incomplete_events,
        ledger.unassigned_count()?
    );
    println!("  collectors:");
    for c in all_collectors() {
        let d = c.detect()?;
        println!(
            "    {:<14} detected={} sources={} {}",
            c.id(),
            if d.detected { "yes" } else { "no" },
            d.source_count,
            d.note
        );
    }
    Ok(())
}

fn cmd_doctor() -> anyhow::Result<()> {
    Config::ensure_global_layout()?;
    let ledger = open_ledger()?;
    let mut issues = 0;
    let check = ledger.integrity_check()?;
    println!("database integrity: {check}");
    if check != "ok" {
        issues += 1;
    }
    for c in all_collectors() {
        match c.health_check() {
            Ok(h) => println!(
                "collector {:<14} {} {}",
                h.agent_id,
                if h.ok { "OK " } else { "WARN" },
                h.detail
            ),
            Err(e) => {
                println!("collector {:<14} ERR  {e}", c.id());
                issues += 1;
            }
        }
    }
    // Pricing signature verification of the stored catalogue (if any).
    match verify_stored_catalogue() {
        Ok(msg) => println!("pricing signature: {msg}"),
        Err(e) => {
            println!("pricing signature: WARN {e}");
            issues += 1;
        }
    }
    println!("service: {}", service::service_status());
    println!("global dir writable: {}", is_writable(&global_dir()));
    if issues > 0 {
        println!("doctor: {issues} issue(s) found");
    } else {
        println!("doctor: healthy");
    }
    Ok(())
}

fn is_writable(p: &Path) -> bool {
    std::fs::metadata(p)
        .map(|m| !m.is_dir() || std::fs::write(p.join(".devmeter-write-test"), b"").is_ok())
        .unwrap_or(false)
        && {
            let t = p.join(".devmeter-write-test");
            let _ = std::fs::remove_file(&t);
            true
        }
}

fn cmd_usage(
    today: bool,
    month: bool,
    from: Option<&str>,
    to: Option<&str>,
    project: Option<&str>,
    client: Option<&str>,
) -> anyhow::Result<()> {
    let ledger = open_ledger()?;
    let cfg = Config::load();
    let (f, t) = period_bounds(today, month, from, to);
    let (pid, cid) = match (&project, &client) {
        (Some(p), _) => (Some(find_project(&ledger, p)?.id), None),
        (_, Some(cn)) => {
            let c = ledger
                .list_clients()?
                .into_iter()
                .find(|c| &c.name == cn)
                .ok_or_else(|| anyhow::anyhow!("client not found: {cn}"))?;
            (None, Some(c.id))
        }
        _ => (None, None),
    };
    let s = ledger.summary(pid.as_deref(), cid.as_deref(), Some(&f), Some(&t), false)?;
    let conv = invoice::to_currency(&cfg, s.api_equivalent_usd_minor, &cfg.default_currency);
    println!("period {} .. {} ({} events)", f, t, s.events);
    println!("  input tokens:      {}", s.input_tokens);
    println!("  output tokens:     {}", s.output_tokens);
    println!("  cache read tokens: {}", s.cache_read_tokens);
    println!("  cache write:       {}", s.cache_write_tokens);
    println!("  reasoning tokens:  {}", s.reasoning_tokens);
    println!(
        "  API-equivalent:    USD {}",
        format_minor(s.api_equivalent_usd_minor, 2)
    );
    println!(
        "  in {}:        {}",
        cfg.default_currency,
        format_minor(conv, 2)
    );
    println!(
        "  unpriced events:   {}  incomplete: {}",
        s.unpriced_events, s.incomplete_events
    );
    println!("\nby agent:");
    for (key, events, inp, outp, usd) in ledger.breakdown_by("agent", pid.as_deref())? {
        println!(
            "  {:<16} events={:<7} in={:<10} out={:<10} USD {}",
            key,
            events,
            inp,
            outp,
            format_minor(usd, 2)
        );
    }
    Ok(())
}

fn cmd_watch(interval: u64) -> anyhow::Result<()> {
    Config::ensure_global_layout()?;
    println!("DevMeter watcher: polling every {interval}s (Ctrl+C to stop)");
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    // Best-effort notify watcher on detected data dirs.
    {
        let tx2 = tx.clone();
        std::thread::spawn(move || {
            use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
            let mut watcher: Option<RecommendedWatcher> = RecommendedWatcher::new(
                move |res: Result<Event, notify::Error>| {
                    if let Ok(ev) = res {
                        if matches!(
                            ev.kind,
                            EventKind::Modify(_) | EventKind::Create(_) | EventKind::Remove(_)
                        ) {
                            let _ = tx2.send(());
                        }
                    }
                },
                notify::Config::default(),
            )
            .ok();
            if let Some(w) = watcher.as_mut() {
                for c in all_collectors() {
                    if let Ok(d) = c.detect() {
                        if let Some(dir) = d.data_dir {
                            if dir.is_dir() {
                                let _ = w.watch(&dir, RecursiveMode::Recursive);
                            }
                        }
                    }
                }
            }
            // Keep the watcher alive in this thread.
            loop {
                std::thread::sleep(std::time::Duration::from_secs(3600));
            }
        });
    }
    let mut last_collect = std::time::Instant::now() - std::time::Duration::from_secs(interval);
    loop {
        let mut due = last_collect.elapsed() >= std::time::Duration::from_secs(interval);
        match rx.recv_timeout(std::time::Duration::from_secs(2)) {
            Ok(()) => {
                // debounce bursts
                std::thread::sleep(std::time::Duration::from_millis(300));
                while rx.try_recv().is_ok() {}
                due = true;
            }
            Err(_) => {}
        }
        if due {
            if let Ok(ledger) = open_ledger() {
                let cfg = Config::load();
                let cat = load_catalogue(&cfg);
                maybe_daily_pricing_check(&ledger, &cfg);
                let rep = collect_all(&ledger, &cfg, &cat, None);
                if rep.inserted > 0 || !rep.warnings.is_empty() {
                    println!(
                        "[{}] collect: +{} inserted, {} dup, {} malformed",
                        now_rfc3339(),
                        rep.inserted,
                        rep.duplicates,
                        rep.skipped_malformed
                    );
                    for w in &rep.warnings {
                        println!("  warning: {w}");
                    }
                }
            }
            last_collect = std::time::Instant::now();
        }
    }
}

// ---- pricing ------------------------------------------------------------

struct Manifest {
    catalogue_version: String,
    sha256: String,
    signature: String,
    url: String,
    published_at: String,
}

fn pricing_dir() -> PathBuf {
    global_dir().join("pricing")
}

fn manifest_url(cfg: &Config) -> String {
    if let Ok(u) = std::env::var("DEVMETER_PRICING_URL") {
        if !u.is_empty() {
            return u;
        }
    }
    cfg.pricing_url
        .clone()
        .unwrap_or_else(|| DEFAULT_PRICING_MANIFEST_URL.to_string())
}

fn parse_manifest(text: &str) -> anyhow::Result<Manifest> {
    let v: serde_json::Value = serde_json::from_str(text)?;
    Ok(Manifest {
        catalogue_version: v["catalogue_version"].as_str().unwrap_or("").into(),
        sha256: v["sha256"].as_str().unwrap_or("").into(),
        signature: v["signature"].as_str().unwrap_or("").into(),
        url: v["url"].as_str().unwrap_or("").into(),
        published_at: v["published_at"].as_str().unwrap_or("").into(),
    })
}

/// Verify catalogue bytes against a manifest: SHA-256 + Ed25519 signature
/// with the maintainer public key embedded in this binary.
fn verify_catalogue_bytes(bytes: &[u8], manifest: &Manifest) -> anyhow::Result<()> {
    let mut h = Sha256::new();
    h.update(bytes);
    let digest = h.finalize();
    let digest_hex = hex::encode(digest);
    if digest_hex != manifest.sha256 {
        anyhow::bail!(
            "catalogue checksum mismatch: manifest {} computed {}",
            manifest.sha256,
            digest_hex
        );
    }
    if manifest.signature.is_empty() {
        anyhow::bail!("manifest has no signature; refusing unverified catalogue");
    }
    use ed25519_dalek::{Signature, Verifier, VerifyingKey};
    let pub_bytes: [u8; 32] = hex::decode(PRICING_PUBKEY_HEX)?
        .try_into()
        .map_err(|_| anyhow::anyhow!("bad embedded public key"))?;
    let vk = VerifyingKey::from_bytes(&pub_bytes)?;
    let sig_bytes: Vec<u8> = hex::decode(&manifest.signature)?;
    let sig = Signature::from_bytes(
        sig_bytes
            .as_slice()
            .try_into()
            .map_err(|_| anyhow::anyhow!("bad signature length"))?,
    );
    vk.verify(&digest, &sig)
        .map_err(|_| anyhow::anyhow!("catalogue signature verification FAILED"))?;
    Ok(())
}

fn verify_stored_catalogue() -> anyhow::Result<String> {
    let dir = pricing_dir();
    let cat_path = dir.join("catalogue.json");
    let man_path = dir.join("manifest.json");
    if !cat_path.exists() {
        return Ok("bundled catalogue in use (no downloaded catalogue stored)".into());
    }
    let manifest_text = std::fs::read_to_string(&man_path)?;
    let manifest = parse_manifest(&manifest_text)?;
    let bytes = std::fs::read(&cat_path)?;
    verify_catalogue_bytes(&bytes, &manifest)?;
    Ok(format!(
        "catalogue {} verified (signed {})",
        manifest.catalogue_version, manifest.published_at
    ))
}

fn http_get(url: &str) -> anyhow::Result<Vec<u8>> {
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()?;
    let resp = client.get(url).send()?;
    if !resp.status().is_success() {
        anyhow::bail!("HTTP {} for {}", resp.status(), url);
    }
    Ok(resp.bytes()?.to_vec())
}

fn cmd_pricing_status() -> anyhow::Result<()> {
    let cfg = Config::load();
    let cat = load_catalogue(&cfg);
    println!("catalogue version: {}", cat.version);
    println!("source:            {}", cat.source);
    println!("models priced:     {}", cat.prices.len());
    println!("manifest URL:      {}", manifest_url(&cfg));
    match verify_stored_catalogue() {
        Ok(m) => println!("stored catalogue:  {m}"),
        Err(e) => println!("stored catalogue:  WARN {e}"),
    }
    Ok(())
}

fn cmd_pricing_check() -> anyhow::Result<()> {
    let cfg = Config::load();
    let url = manifest_url(&cfg);
    println!("checking {url}");
    let bytes = http_get(&url)?;
    let manifest = parse_manifest(&String::from_utf8_lossy(&bytes))?;
    let current = load_catalogue(&cfg).version;
    if manifest.catalogue_version == current {
        println!("catalogue {} is up to date", current);
    } else {
        println!(
            "catalogue {} available (published {}) — run `devmeter pricing update`",
            manifest.catalogue_version, manifest.published_at
        );
    }
    Ok(())
}

fn cmd_pricing_update() -> anyhow::Result<()> {
    let cfg = Config::load();
    let url = manifest_url(&cfg);
    let manifest_text = String::from_utf8_lossy(&http_get(&url)?).into_owned();
    let manifest = parse_manifest(&manifest_text)?;
    let cat_url = if manifest.url.is_empty() {
        manifest_url(&cfg)
    } else {
        manifest.url.clone()
    };
    let bytes = http_get(&cat_url)?;
    verify_catalogue_bytes(&bytes, &manifest)?;
    // Only now, after verification, persist.
    let dir = pricing_dir();
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join("catalogue.json.tmp");
    std::fs::write(&tmp, &bytes)?;
    std::fs::rename(&tmp, dir.join("catalogue.json"))?;
    std::fs::write(dir.join("manifest.json"), &manifest_text)?;
    if let Ok(ledger) = open_ledger() {
        let _ = ledger.set_meta("catalogue_version", &manifest.catalogue_version);
        let _ = ledger.set_meta("pricing_last_check", &now_rfc3339());
    }
    println!(
        "pricing catalogue {} updated and verified ({} bytes)",
        manifest.catalogue_version,
        bytes.len()
    );
    Ok(())
}

fn cmd_pricing_history() -> anyhow::Result<()> {
    let dir = pricing_dir();
    println!("pricing directory: {}", dir.display());
    let man = dir.join("manifest.json");
    if man.exists() {
        let m = parse_manifest(&std::fs::read_to_string(&man)?)?;
        println!(
            "stored: catalogue {} published {} sha256 {}",
            m.catalogue_version, m.published_at, m.sha256
        );
    } else {
        println!(
            "no downloaded catalogue; using bundled {}",
            devmeter_core::catalogue::CATALOGUE_VERSION
        );
    }
    if let Ok(ledger) = open_ledger() {
        if let Ok(Some(v)) = ledger.get_meta("pricing_last_check") {
            println!("last update check: {v}");
        }
    }
    Ok(())
}

fn cmd_pricing_verify() -> anyhow::Result<()> {
    let msg = verify_stored_catalogue()?;
    println!("{msg}");
    Ok(())
}

fn maybe_daily_pricing_check(ledger: &Ledger, cfg: &Config) {
    if !cfg.check_pricing_daily {
        return;
    }
    let last = ledger.get_meta("pricing_last_check").ok().flatten();
    let due = match &last {
        None => true,
        Some(ts) => {
            let now = chrono::Utc::now();
            match chrono::DateTime::parse_from_rfc3339(ts) {
                Ok(t) => (now - t.with_timezone(&chrono::Utc)).num_hours() >= 24,
                Err(_) => true,
            }
        }
    };
    if due {
        match cmd_pricing_update_inner() {
            Ok(()) => {
                let _ = ledger.set_meta("pricing_last_check", &now_rfc3339());
            }
            Err(e) => {
                eprintln!("pricing check failed (continuing offline): {e:#}");
                let _ = ledger.set_meta("pricing_last_check", &now_rfc3339());
            }
        }
    }
}

fn cmd_pricing_update_inner() -> anyhow::Result<()> {
    cmd_pricing_update()
}

// ---- subscriptions ------------------------------------------------------

fn cmd_allocate(subscription: Option<&str>, method: Option<&str>) -> anyhow::Result<()> {
    let ledger = open_ledger()?;
    if let Some(m) = method {
        devmeter_core::allocation::AllocationMethod::parse(m)
            .ok_or_else(|| anyhow::anyhow!("unknown allocation method: {m}"))?;
    }
    let projects = ledger.list_projects()?;
    for mut sub in ledger.list_subscriptions()? {
        if subscription.is_some_and(|want| sub.id != want) {
            continue;
        }
        if let Some(m) = method {
            sub.allocation_method = m.to_string();
        }
        let shares = costs::split_subscription(&ledger, &sub)?;
        if shares.is_empty() {
            println!(
                "{} {}: no usage in {}..{} to split it by",
                sub.provider, sub.plan_name, sub.period_start, sub.period_end
            );
        }
        let pairs: Vec<(String, i64)> = shares
            .iter()
            .filter_map(|s| Some((s.project_id.clone()?, s.allocation_minor)))
            .collect();
        ledger.set_allocations(&sub.id, &pairs, &sub.allocation_method)?;
        println!(
            "{} {} {} ({} projects, method={})",
            sub.provider,
            sub.plan_name,
            money(sub.amount_minor, &sub.currency),
            pairs.len(),
            sub.allocation_method
        );
        for s in &shares {
            let name = match &s.project_id {
                Some(pid) => projects
                    .iter()
                    .find(|p| &p.id == pid)
                    .map_or("?", |p| p.name.as_str()),
                None => "(unassigned usage)",
            };
            println!(
                "  {:<28} {}",
                name,
                money(s.allocation_minor, &sub.currency)
            );
        }
    }
    Ok(())
}

fn cmd_costs(month: Option<String>, range: Option<(String, String)>) -> anyhow::Result<()> {
    let (from, to) = match range {
        Some((f, t)) => {
            for d in [&f, &t] {
                chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d")
                    .map_err(|_| anyhow::anyhow!("invalid date: {d} (expected YYYY-MM-DD)"))?;
            }
            (format!("{f}T00:00:00Z"), next_day(&t))
        }
        None => costs::month_window(
            &month.unwrap_or_else(|| chrono::Utc::now().format("%Y-%m").to_string()),
        )?,
    };
    let ledger = open_ledger()?;
    let r = costs::cost_per_client(&ledger, &Config::load(), &from, &to)?;
    println!(
        "cost per client, from {} to before {} ({})",
        &from[..10],
        &to[..10],
        r.currency
    );
    println!(
        "{:<24} {:>14} {:>14} {:>14} {:>14}",
        "client", "subscriptions", "API usage", "TOTAL COST", "at API prices"
    );
    let total = |f: fn(&costs::ClientCost) -> i64| r.clients.iter().map(f).sum::<i64>();
    let sum = costs::ClientCost {
        client: "total".into(),
        subscription_minor: total(|c| c.subscription_minor),
        api_minor: total(|c| c.api_minor),
        total_minor: total(|c| c.total_minor),
        api_value_minor: total(|c| c.api_value_minor),
    };
    for c in r.clients.iter().chain([&sum]) {
        println!(
            "{:<24} {:>14} {:>14} {:>14} {:>14}",
            c.client,
            format_minor(c.subscription_minor, 2),
            format_minor(c.api_minor, 2),
            format_minor(c.total_minor, 2),
            format_minor(c.api_value_minor, 2)
        );
    }
    for n in &r.notes {
        println!("note: {n}");
    }
    Ok(())
}

fn next_day(date: &str) -> String {
    use chrono::{Duration, NaiveDate};
    match NaiveDate::parse_from_str(date, "%Y-%m-%d") {
        Ok(d) => format!("{}T00:00:00Z", (d + Duration::days(1)).format("%Y-%m-%d")),
        Err(_) => format!("{}T00:00:00Z", date),
    }
}

// ---- invoices -----------------------------------------------------------

fn print_invoice_preview(p: &invoice::InvoicePreview, project_name: &str, from: &str, to: &str) {
    let c = &p.currency;
    println!(
        "invoice preview — project {} period {}..{}",
        project_name, from, to
    );
    println!("  events:               {}", p.events);
    println!("  input tokens:         {}", p.input_tokens);
    println!("  output tokens:        {}", p.output_tokens);
    println!("  cache read tokens:    {}", p.cache_read_tokens);
    println!("  cache write tokens:   {}", p.cache_write_tokens);
    println!(
        "  unpriced events:      {} (excluded from pricing)",
        p.unpriced_events
    );
    println!(
        "  usage at API prices:  USD {} (information only)",
        format_minor(p.api_equivalent_usd_minor, 2)
    );
    println!(
        "  API usage charged:    {}",
        money(p.math.api_equivalent_minor, c)
    );
    println!(
        "  subscription share:   {}",
        money(p.math.subscription_allocation_minor, c)
    );
    println!("  base:                 {}", money(p.math.base_minor, c));
    println!("  markup:               {}", money(p.math.markup_minor, c));
    println!("  tax:                  {}", money(p.math.tax_minor, c));
    println!("  TOTAL:                {}", money(p.math.total_minor, c));
}

fn cmd_invoice_preview(
    project: &str,
    from_in: &str,
    to_in: &str,
    markup_bp: Option<i64>,
    tax_bp: Option<i64>,
    basis: Basis,
    generate: bool,
) -> anyhow::Result<()> {
    let ledger = open_ledger()?;
    let cfg = Config::load();
    let cat = load_catalogue(&cfg);
    let proj = find_project(&ledger, project)?;
    let from = format!("{}T00:00:00Z", from_in);
    let to = next_day(to_in);
    let p = invoice::preview(
        &ledger,
        &cfg,
        &proj.id,
        proj.client_id.as_deref(),
        &proj.currency,
        &from,
        &to,
        markup_bp,
        tax_bp,
        basis,
    )?;
    print_invoice_preview(&p, &proj.name, from_in, to_in);
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    for sub in ledger.list_subscriptions()? {
        if sub.period_end >= today && p.charges.iter().any(|c| c.subscription_id == sub.id) {
            println!(
                "note: {} {} runs until {}; the share can still change until then",
                sub.provider, sub.plan_name, sub.period_end
            );
        }
    }
    if !generate {
        println!(
            "(preview only — nothing written. Use `devmeter invoice generate ...` to create a DRAFT.)"
        );
        return Ok(());
    }
    let client_name = match &proj.client_id {
        Some(cid) => ledger
            .list_clients()?
            .into_iter()
            .find(|c| &c.id == cid)
            .map(|c| c.name),
        None => None,
    };
    let row = invoice::to_invoice_row(
        &ledger,
        &p,
        &proj.id,
        proj.client_id.as_deref(),
        from_in,
        to_in,
        "DRAFT",
    )?;
    let snap = invoice::snapshot_json(&p, &proj.name, client_name.as_deref(), &cat.version);
    ledger.create_invoice(&row, &snap, &p.charges)?;
    let _ = ledger.audit("invoice", &row.id, "create_draft", &row.number);
    // Render DRAFT pdf + csv evidence.
    let out_dir = global_dir().join("invoices");
    std::fs::create_dir_all(&out_dir)?;
    let dev_line = cfg.developer.name.clone();
    let pdf_path = out_dir.join(format!("{}.pdf", row.number));
    invoice::write_pdf(
        &pdf_path,
        &row,
        &proj.name,
        client_name.as_deref(),
        dev_line.as_deref(),
    )?;
    let csv_path = out_dir.join(format!("{}-usage.csv", row.number));
    let n = invoice::write_csv(&csv_path, &ledger, &proj.id, &from, &to)?;
    println!("draft invoice {} created ({} evidence rows)", row.number, n);
    println!("  PDF: {}", pdf_path.display());
    println!("  CSV: {}", csv_path.display());
    println!("finalize with: devmeter invoice finalize {}", row.number);
    Ok(())
}

fn cmd_invoice_finalize(id: &str) -> anyhow::Result<()> {
    let ledger = open_ledger()?;
    let inv = ledger
        .get_invoice(id)?
        .ok_or_else(|| anyhow::anyhow!("invoice not found: {id}"))?;
    let marked = invoice::finalize(&ledger, &inv)?;
    let proj_id = inv.project_id.clone().unwrap_or_default();
    let refreshed = ledger.get_invoice(&inv.id)?.unwrap();
    let out_dir = global_dir().join("invoices");
    std::fs::create_dir_all(&out_dir)?;
    let pdf_path = out_dir.join(format!("{}.pdf", refreshed.number));
    let proj_name = ledger
        .list_projects()?
        .into_iter()
        .find(|p| p.id == proj_id)
        .map(|p| p.name)
        .unwrap_or_else(|| "Project".into());
    invoice::write_pdf(&pdf_path, &refreshed, &proj_name, None, None)?;
    println!(
        "invoice {} FINALIZED ({} events marked invoiced)",
        refreshed.number, marked
    );
    println!("  PDF: {}", pdf_path.display());
    Ok(())
}

// ---- export & ingest ----------------------------------------------------

fn cmd_export(project: Option<&str>) -> anyhow::Result<()> {
    let ledger = open_ledger()?;
    let proj = match project {
        Some(p) => find_project(&ledger, p)?,
        None => {
            let cwd = std::env::current_dir()?;
            let root = git_root(&cwd).unwrap_or(cwd);
            find_project(&ledger, &root.to_string_lossy())?
        }
    };
    let events = ledger.events_for_project(
        &proj.id,
        "1970-01-01T00:00:00Z",
        "2999-01-01T00:00:00Z",
        false,
    )?;
    let dm = Path::new(&proj.root_path).join(".devmeter");
    std::fs::create_dir_all(dm.join("exports"))?;
    let jsonl_path = dm.join("usage.jsonl");
    let mut buf = String::new();
    for e in &events {
        buf.push_str(&serde_json::to_string(e)?);
        buf.push('\n');
    }
    std::fs::write(&jsonl_path, &buf)?;
    let mut h = Sha256::new();
    h.update(buf.as_bytes());
    let checksum = hex::encode(h.finalize());
    let s = ledger.summary(Some(&proj.id), None, None, None, false)?;
    let summary = serde_json::json!({
        "project_id": proj.id,
        "project": proj.name,
        "root_path": proj.root_path,
        "currency": proj.currency,
        "exported_at": now_rfc3339(),
        "events": s.events,
        "input_tokens": s.input_tokens,
        "output_tokens": s.output_tokens,
        "cache_read_tokens": s.cache_read_tokens,
        "cache_write_tokens": s.cache_write_tokens,
        "reasoning_tokens": s.reasoning_tokens,
        "api_equivalent_usd_minor": s.api_equivalent_usd_minor,
        "unpriced_events": s.unpriced_events,
        "checksum_sha256": checksum,
    });
    let summary_path = dm.join("summary.json");
    std::fs::write(&summary_path, serde_json::to_string_pretty(&summary)?)?;
    let csv_path = dm.join("exports").join("usage.csv");
    let _ = invoice::write_csv(
        &csv_path,
        &ledger,
        &proj.id,
        "1970-01-01T00:00:00Z",
        "2999-01-01T00:00:00Z",
    )?;
    ledger.record_export(
        &proj.id,
        &jsonl_path.to_string_lossy(),
        s.events as i64,
        &checksum,
    )?;
    println!("exported {} events -> {}", s.events, jsonl_path.display());
    println!("summary: {}", summary_path.display());
    println!("csv:     {}", csv_path.display());
    Ok(())
}

fn cmd_ingest(
    format: &str,
    file: Option<&Path>,
    stdin: bool,
    project: Option<&str>,
) -> anyhow::Result<()> {
    if !format.eq_ignore_ascii_case("jsonl") {
        anyhow::bail!("unsupported ingest format: {format} (only jsonl)");
    }
    let mut text = String::new();
    if stdin {
        std::io::stdin().read_to_string(&mut text)?;
    } else if let Some(f) = file {
        text = std::fs::read_to_string(f)?;
    } else {
        anyhow::bail!("specify --stdin or --file PATH");
    }
    let ledger = open_ledger()?;
    let cfg = Config::load();
    let cat = load_catalogue(&cfg);
    let outcome = generic::parse_generic_jsonl(&text);
    for e in &outcome.errors {
        eprintln!("warning: {e}");
    }
    let forced_project = match project {
        Some(p) => Some(find_project(&ledger, p)?),
        None => None,
    };
    let (mut inserted, mut dup, mut updated) = (0usize, 0usize, 0usize);
    for mut ev in outcome.events {
        if let Some(p) = &forced_project {
            ev.attribution.project_id = Some(p.id.clone());
            ev.attribution.client_id = p.client_id.clone();
            ev.attribution.confidence = "explicit".into();
        }
        let (usd, confidence, pv, family) =
            price_event(&cat, &ev.model.provider, &ev.model.model_id, &ev.usage);
        ev.accounting.api_equivalent_minor = usd.map(exact_to_minor);
        ev.accounting.confidence = confidence;
        ev.accounting.pricing_version = pv.clone();
        match ledger.insert_event(&ev, usd, pv.as_deref(), family.as_deref()) {
            Ok(devmeter_db::InsertOutcome::Inserted) => inserted += 1,
            Ok(devmeter_db::InsertOutcome::Updated) => updated += 1,
            Ok(devmeter_db::InsertOutcome::Duplicate) => dup += 1,
            Err(e) => eprintln!("warning: insert failed: {e}"),
        }
    }
    println!(
        "ingest: inserted={inserted} updated={updated} duplicates={dup} errors={}",
        outcome.errors.len()
    );
    Ok(())
}
