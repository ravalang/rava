//! `site-server`: serve the site, report its usage, or forget a person's records.
//!
//!   site-server serve --site DIR --usage DIR --listen ADDR [--releases DIR] [--geo FILE]
//!                     [--forwarded-header NAME] [--secure-cookies]
//!   site-server report --usage DIR
//!   site-server forget --usage DIR (--address ADDRESS | --visitor ID)
//!
//! `serve` has no defaults: the folder it reads, the folder it writes and the address it listens
//! on are named by the operator.

use rava_site_server::{app, forget, geo, report};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage:
  site-server serve --site DIR --usage DIR --listen ADDR [--releases DIR] [--geo FILE] [--forwarded-header NAME] [--secure-cookies]
  site-server report --usage DIR
  site-server forget --usage DIR (--address ADDRESS | --visitor ID)";

struct Options {
    values: HashMap<String, String>,
    flags: Vec<String>,
}

fn parse(arguments: &[String], values: &[&str], flags: &[&str]) -> Result<Options, String> {
    let mut options = Options {
        values: HashMap::new(),
        flags: Vec::new(),
    };
    let mut iterator = arguments.iter();
    while let Some(argument) = iterator.next() {
        let name = argument
            .strip_prefix("--")
            .ok_or_else(|| format!("unexpected argument {argument}"))?;
        if flags.contains(&name) {
            options.flags.push(name.to_owned());
        } else if values.contains(&name) {
            let value = iterator
                .next()
                .ok_or_else(|| format!("--{name} needs a value"))?;
            if options
                .values
                .insert(name.to_owned(), value.clone())
                .is_some()
            {
                return Err(format!("--{name} is given twice"));
            }
        } else {
            return Err(format!("unknown option --{name}"));
        }
    }
    Ok(options)
}

impl Options {
    fn required(&self, name: &str) -> Result<&str, String> {
        self.values
            .get(name)
            .map(String::as_str)
            .ok_or_else(|| format!("--{name} is required"))
    }
}

fn run() -> Result<(), String> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let (command, rest) = arguments.split_first().ok_or("a command is required")?;
    match command.as_str() {
        "serve" => {
            let options = parse(
                rest,
                &[
                    "site",
                    "usage",
                    "listen",
                    "releases",
                    "geo",
                    "forwarded-header",
                ],
                &["secure-cookies"],
            )?;
            let site = PathBuf::from(options.required("site")?);
            let usage = PathBuf::from(options.required("usage")?);
            let listen: SocketAddr = options
                .required("listen")?
                .parse()
                .map_err(|error| format!("--listen: {error}"))?;
            if !site.join("index.html").is_file() {
                return Err(format!(
                    "--site {}: no index.html (is this the site's out folder?)",
                    site.display()
                ));
            }
            let releases = options.values.get("releases").map(PathBuf::from);
            if let Some(releases) = releases.as_ref().filter(|releases| !releases.is_dir()) {
                return Err(format!("--releases {}: not a folder", releases.display()));
            }
            let locator: Box<dyn geo::Locate> = match options.values.get("geo") {
                Some(file) => Box::new(geo::Database::open(&PathBuf::from(file))?),
                None => Box::new(geo::Unknown),
            };
            let config = app::Config {
                site: site.clone(),
                usage: usage.clone(),
                releases,
                forwarded_header: options.values.get("forwarded-header").cloned(),
                secure_cookies: options.flags.iter().any(|flag| flag == "secure-cookies"),
            };
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .map_err(|error| error.to_string())?;
            runtime.block_on(async move {
                let app = app::build(config, locator)
                    .map_err(|error| format!("--usage {}: {error}", usage.display()))?;
                let listener = tokio::net::TcpListener::bind(listen)
                    .await
                    .map_err(|error| format!("{listen}: {error}"))?;
                // The address actually bound, so that `--listen 127.0.0.1:0` reports its port.
                let bound = listener.local_addr().map_err(|error| error.to_string())?;
                println!(
                    "site-server: listening on {bound}; site {}; usage {}",
                    site.display(),
                    usage.display()
                );
                std::io::Write::flush(&mut std::io::stdout()).map_err(|error| error.to_string())?;
                axum::serve(
                    listener,
                    app.router
                        .into_make_service_with_connect_info::<SocketAddr>(),
                )
                .with_graceful_shutdown(shutdown())
                .await
                .map_err(|error| error.to_string())?;
                app.recorder.flush().await;
                Ok::<(), String>(())
            })
        }
        "report" => {
            let options = parse(rest, &["usage"], &[])?;
            let records = report::read(&PathBuf::from(options.required("usage")?))
                .map_err(|error| error.to_string())?;
            print!("{}", report::render(&records));
            Ok(())
        }
        "forget" => {
            let options = parse(rest, &["usage", "address", "visitor"], &[])?;
            let (address, visitor) = (
                options.values.get("address").map(String::as_str),
                options.values.get("visitor").map(String::as_str),
            );
            if address.is_none() == visitor.is_none() {
                return Err("give exactly one of --address and --visitor".into());
            }
            let outcome =
                forget::forget(&PathBuf::from(options.required("usage")?), address, visitor)
                    .map_err(|error| error.to_string())?;
            println!(
                "removed {} records from {} files",
                outcome.removed, outcome.files
            );
            Ok(())
        }
        other => Err(format!("unknown command {other}")),
    }
}

async fn shutdown() {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = signal(SignalKind::terminate()).expect("a SIGTERM handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate.recv() => {}
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("site-server: {message}\n{USAGE}");
            ExitCode::from(2)
        }
    }
}
