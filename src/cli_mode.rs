use anyhow::{bail, Result};
use clap::{Parser, Subcommand};
use minga::{session::Session, MingaClient};

#[derive(Parser)]
#[command(name = "minga", about = "Minga API CLI", version = "0.1.0")]
struct Cli {
    #[arg(long, default_value = "https://api.us.minga.io")]
    api_url: String,

    /// Firebase refresh token (overrides saved session)
    #[arg(long)]
    refresh_token: Option<String>,

    /// Firebase ID token (overrides saved session)
    #[arg(long)]
    id_token: Option<String>,

    #[arg(long)]
    cookies: Option<String>,

    /// Path to session file (default: /tmp/minga_session.json)
    #[arg(long)]
    session_file: Option<String>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Authenticate and save session to /tmp/minga_session.json
    Login { refresh_token: String },
    /// Print the current user profile
    Whoami,
    /// List accessible mingas (from OnStartup)
    #[clap(name = "list-mingas")]
    ListMingas,
    /// Show full profile for the logged-in user
    Profile,
    /// Show today's class schedule
    Schedule,
    /// Show notifications
    Notifications {
        /// Number to fetch (default 25)
        #[arg(default_value = "25")]
        limit: i32,
    },
    /// Mark all notifications as viewed
    #[clap(name = "notifs-viewed")]
    NotifsViewed,
    /// List upcoming FlexTime periods
    #[clap(name = "flex-periods")]
    FlexPeriods,
    /// List activities for a FlexTime period
    #[clap(name = "flex-activities")]
    FlexActivities { period_id: i64 },
    /// List hall pass types
    #[clap(name = "hp-types")]
    HallPassTypes,
    /// List grantors who can approve hall passes
    #[clap(name = "hp-grantors")]
    HallPassGrantors,
    /// Create a hall pass
    #[clap(name = "hp-create")]
    HallPassCreate {
        /// Hall pass type ID (from hp-types)
        type_id: i64,
    },
    /// Show active hall passes for the current user
    #[clap(name = "hp-active")]
    HallPassActive,
    /// Add points to a person
    #[clap(name = "add-points")]
    AddPoints { person_hash: String, amount: i32, reason: String },
    /// Search everything
    Search { query: String },
}

async fn auth(cli: &Cli) -> Result<MingaClient> {
    let mut config = minga::MingaConfig::new(&cli.api_url);
    if let Some(ref path) = cli.cookies {
        config.cookie_path = Some(path.clone());
    }
    let client = MingaClient::from_config(&config);

    // Priority: explicit flags > saved session
    if let Some(ref rt) = cli.refresh_token {
        client.login_with_refresh_token(rt).await?;
        return Ok(client);
    }
    if let Some(ref tok) = cli.id_token {
        client.login_with_id_token(tok).await?;
        return Ok(client);
    }

    // Try saved session
    let session_path = cli.session_file.as_deref()
        .map(std::path::PathBuf::from)
        .unwrap_or_else(Session::default_path);
    if let Some(sess) = Session::load_from(&session_path) {
        if sess.has_refresh_token() {
            client.login_with_refresh_token(&sess.refresh_token).await?;
            return Ok(client);
        }
    }

    bail!("No credentials. Run `minga login <refresh_token>` or pass --refresh-token.");
}

fn print_person(p: &minga::Person) {
    let name = p.identity.as_ref()
        .map(|i| format!("{} {}", i.first_name, i.last_name))
        .unwrap_or_default();
    println!("  {} | role={} | active={}", name, p.account_role_type, p.active);
}

pub fn run() -> Result<()> {
    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(async {
        let cli = Cli::parse();

        match &cli.command {
            Commands::Login { refresh_token } => {
                let mut config = minga::MingaConfig::new(&cli.api_url);
                if let Some(ref path) = cli.cookies { config.cookie_path = Some(path.clone()); }
                let client = MingaClient::from_config(&config);
                let fb = client.login_with_refresh_token(refresh_token).await?;
                let v = client.validate().await?;
                let startup = client.on_startup().await.ok();

                let person_name = v.person_info.as_ref().map(|p| p.name.as_str()).unwrap_or("").to_string();
                let (minga_hash, minga_name) = startup
                    .and_then(|r| r.minga_list)
                    .and_then(|ml| ml.items.into_iter().next())
                    .map(|m| (m.hash, m.name))
                    .unwrap_or_default();

                let session = Session {
                    refresh_token: refresh_token.clone(),
                    id_token: fb.id_token.clone(),
                    expires_at: Some(fb.expires_at),
                    person_hash: v.custom_auth_token.clone(),
                    person_name: person_name.clone(),
                    minga_hash,
                    minga_name,
                    api_url: cli.api_url.clone(),
                };

                let session_path = cli.session_file.as_deref()
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(Session::default_path);
                session.save_to(&session_path)?;

                println!("Login successful!");
                println!("  Name: {}", person_name);
                println!("  Person hash: {}", v.custom_auth_token);
                println!("  Session saved to: {}", session_path.display());
                return Ok(());
            }
            _ => {}
        }

        let client = auth(&cli).await?;

        match &cli.command {
            Commands::Login { .. } => unreachable!(),

            Commands::Whoami => {
                let v = client.validate().await?;
                let name = v.person_info.map(|p| p.name).unwrap_or_default();
                println!("Person hash: {}", v.custom_auth_token);
                println!("Name:        {}", name);
            }

            Commands::ListMingas => {
                let resp = client.on_startup().await?;
                let items = resp.minga_list.map(|ml| ml.items).unwrap_or_default();
                println!("Mingas ({}):", items.len());
                for m in &items {
                    println!("  - {} ({})", m.name, m.hash);
                }
            }

            Commands::Profile => {
                let v = client.validate().await?;
                let hash = v.custom_auth_token;
                let name = v.person_info.map(|p| p.name).unwrap_or_default();
                let detail = client.read_person_detail(&hash).await?;
                println!("Name:  {}", name);
                println!("Hash:  {}", hash);
                if let Some(p) = detail.person {
                    println!("Role:  {}", p.account_role_type);
                    println!("Color: {}", p.color);
                    if let Some(v) = p.view {
                        println!("Grade: {}", v.grade);
                        for e in &v.parent_email { println!("Parent email: {}", e); }
                    }
                }
            }

            Commands::Schedule => {
                let v = client.validate().await?;
                let hash = v.custom_auth_token;
                let now = chrono::Local::now();
                use chrono::Datelike;
                let resp = client.get_student_schedule(&hash, now.year(), now.month() as i32, now.day() as i32).await?;
                let mut items = resp.items;
                items.sort_by(|a, b| a.start_time.cmp(&b.start_time));
                println!("Schedule for {} ({} classes):", now.format("%Y-%m-%d"), items.len());
                for s in &items {
                    println!("  {}–{}  {:22}  {}  {}", s.start_time, s.end_time, s.class_name, s.period, s.teacher);
                }
            }

            Commands::Notifications { limit } => {
                let resp = client.get_notifications(*limit).await?;
                let notifs: Vec<_> = resp.items.into_iter().filter_map(|e| e.notification).collect();
                println!("Notifications ({}):", notifs.len());
                for n in &notifs {
                    let viewed = if n.viewed == 0 { "●" } else { " " };
                    println!("  {} {} — {}", viewed, n.title, n.body.lines().next().unwrap_or(""));
                }
            }

            Commands::NotifsViewed => {
                let resp = client.mark_all_viewed().await?;
                println!("Marked {} notifications as viewed.", resp.count);
            }

            Commands::FlexPeriods => {
                let now = chrono::Local::now();
                let start = minga::pb::flex_time::FlexTimestamp {
                    year: now.format("%Y").to_string().parse().unwrap_or(2026),
                    month: now.format("%m").to_string().parse().unwrap_or(1),
                    day: now.format("%d").to_string().parse().unwrap_or(1),
                    extra: 1,
                };
                let end = {
                    let d = now + chrono::Duration::days(60);
                    minga::pb::flex_time::FlexTimestamp {
                        year: d.format("%Y").to_string().parse().unwrap_or(2026),
                        month: d.format("%m").to_string().parse().unwrap_or(12),
                        day: d.format("%d").to_string().parse().unwrap_or(31),
                        extra: 1,
                    }
                };
                let resp = client.list_minimal_flex_periods(start, end).await?;
                println!("FlexTime periods ({}):", resp.periods.len());
                for p in &resp.periods {
                    let date = p.date.as_ref().map(|d| format!("{}-{:02}-{:02}", d.year, d.month, d.day)).unwrap_or_default();
                    println!("  id={:<8} {} | {} | {} – {}", p.id, p.name, date, p.start_time, p.end_time);
                }
            }

            Commands::FlexActivities { period_id } => {
                let resp = client.list_flex_activity_instances(*period_id).await?;
                println!("Activities for period {} ({}):", period_id, resp.instances.len());
                for inst in &resp.instances {
                    let act = inst.activity.as_ref();
                    let name = act.map(|a| a.name.as_str()).unwrap_or("?");
                    let room = act.map(|a| a.room.as_str()).unwrap_or("");
                    let cap = act.map(|a| a.capacity).unwrap_or(0);
                    let reg = act.map(|a| a.registered_count).unwrap_or(0);
                    println!("  id={:<10} {} [{}] ({}/{})", inst.id, name, room, reg, cap);
                }
            }

            Commands::HallPassTypes => {
                let resp = client.get_hall_pass_types(true).await?;
                println!("Hall pass types ({}):", resp.types.len());
                for t in &resp.types {
                    println!("  id={:<8} {} ({}min) color={}", t.id, t.name, t.duration_minutes, t.color);
                }
            }

            Commands::HallPassGrantors => {
                let resp = client.get_hall_pass_grantors().await?;
                println!("Hall pass grantors ({}):", resp.persons.len());
                for g in &resp.persons {
                    println!("  {} {} ({})", g.first_name, g.last_name, &g.hash[..8.min(g.hash.len())]);
                }
            }

            Commands::HallPassCreate { type_id } => {
                let v = client.validate().await?;
                let student_hash = v.custom_auth_token;
                let resp = client.create_hall_pass(*type_id, &student_hash).await?;
                println!("Hall pass created! id={}", resp.id);
            }

            Commands::HallPassActive => {
                let v = client.validate().await?;
                let resp = client.get_hall_passes_for_recipient(&v.custom_auth_token).await?;
                if resp.passes.is_empty() {
                    println!("No active hall passes.");
                } else {
                    println!("Active hall passes ({}):", resp.passes.len());
                    for p in &resp.passes {
                        println!("  id={} | {} | {} – {}", p.id, p.type_name, p.start_time, p.end_time);
                    }
                }
            }

            Commands::AddPoints { person_hash, amount, reason } => {
                let resp = client.add_points(&[person_hash.clone()], *amount, reason, "").await?;
                println!("AddPoints: status={:?}", resp.status);
            }

            Commands::Search { query } => {
                let resp = client.search(query).await?;
                println!("People: {}", resp.person_results.len());
                for p in &resp.person_results { print_person(p); }
            }
        }

        Ok(())
    })
}
